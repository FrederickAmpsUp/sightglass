// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::sync::{Arc, Mutex, atomic::AtomicBool};

use glam::Vec4Swizzles;
use kira::sound::static_sound::{StaticSoundData, StaticSoundHandle};
use winit::{keyboard::KeyCode, window::Window};

use crate::{
    assets::{ser::LevelSet, AssetManager}, clock::Clock, keyboard::KeyboardState, mouse::MouseState, player::Player, renderer::Renderer, scene::Scene, sound::SoundManager, transform::Transform, viewport::Viewport,
};

use rapier2d::prelude::*;

#[derive(Clone)]
pub enum EntityHandle {
    Raw(hecs::Entity),
    Label(String)
}

#[derive(Clone)]
pub enum Action {
    Inhabit(EntityHandle),
    PlaySound {
        filename: String,
        channel: Option<String>,
        priority: u32,
        sound: Option<StaticSoundData>,
        handle: Option<Arc<Mutex<StaticSoundHandle>>>,
    },
    LoadScene { filename: String },
    NextLevel,
    After(f32, Box<Action>),
    Parallel(Vec<Action>),
    Once(Box<Action>, Arc<AtomicBool>),
    If(crate::entity::components::Condition, Box<Action>, Option<Box<Action>>),
    AddComponent(EntityHandle, crate::assets::ser::Component),
}

pub struct Engine {
    pub renderer: Renderer,
    pub sound_manager: SoundManager,
    pub asset_manager: AssetManager,

    pub clock: Clock,

    pub level_set: Option<LevelSet>,
    pub level_set_filename: Option<String>,
    pub current_level: Option<String>,

    pub scene: Option<Scene>,
    pub scene_template: Option<crate::assets::ser::Scene>,
    pub scene_filename: Option<String>,

    pub after_actions: Vec<(f32, Action)>,

    pub actions_this_frame: Vec<Action>,

    pub hovered_entity: Option<hecs::Entity>,

    pub player: Player,

    pub physics_accumulator: f32,

    pub viewport: Viewport,

    pub mouse: MouseState,
    pub keyboard: KeyboardState,

    pub sensor_count: u32,

    pub egui_state: egui_winit::State,
    pub egui_viewport_info: egui::ViewportInfo,

    #[cfg(feature = "editor")]
    pub editor_state: crate::editor::EditorState,

    pub window: Arc<Window>,
}

impl Engine {
    const PHYSICS_DT: f32 = 1.0 / 120.0;

    const MU_K: f32 = 100.0;

    const DOOR_OPEN_SPEED: f32 = 5.0;
    const VIEWPORT_SPEED: f32 = 16.0;
    const DEATH_DIM_SPEED: f32 = 5.0;

    const REQUIRED_COLOR_SENSOR_PURITY: f32 = 0.8;

    pub async fn new(window: Arc<Window>) -> anyhow::Result<Self> {
        let asset_manager = AssetManager::new();

        let egui_ctx = egui::Context::default();
        egui_ctx.set_zoom_factor(0.8);
        let egui_state = egui_winit::State::new(
            egui_ctx, egui::ViewportId::ROOT,
            &window.clone(), Some(1.0),
            Some(winit::window::Theme::Dark),
            Some(2048)
        );

        let mut renderer = Renderer::new(window.clone(), egui_state.egui_ctx().clone()).await?;
        renderer.set_brightness(1.0);

        Ok(Self {
            renderer,
            sound_manager: SoundManager::new()?,
            asset_manager: asset_manager.clone(),
            clock: Clock::new(),
            level_set: None,
            level_set_filename: Some("demo.LevelSet.ron".to_string()),
            current_level: None,
            scene: None,
            scene_template: None,
            scene_filename: None,
            after_actions: Vec::new(),
            actions_this_frame: Vec::new(),
            hovered_entity: None,
            player: Player::new(),
            physics_accumulator: 0.0,
            viewport: Viewport {
                center: Vec2::new(512.0, 512.0),
                width: 256.0, // update from player
            },
            mouse: MouseState::default(),
            keyboard: KeyboardState::new(),
            sensor_count: 0,

            egui_state,
            egui_viewport_info: egui::ViewportInfo::default(),

            #[cfg(feature = "editor")]
            editor_state: crate::editor::EditorState::new(asset_manager),

            window,
        })
    }

    pub fn handle_key(&mut self, code: KeyCode, is_pressed: bool) {
        self.keyboard.update(code, is_pressed);
    }

    pub fn handle_mouse_button(&mut self, button: winit::event::MouseButton, is_pressed: bool) {
        match button {
            winit::event::MouseButton::Left => self.mouse.lmb.update(is_pressed),
            winit::event::MouseButton::Right => self.mouse.rmb.update(is_pressed),
            _ => {}
        }
    }

    pub fn handle_mouse_move(&mut self, position: winit::dpi::PhysicalPosition<f64>) {
        self.mouse
            .set_position(Vec2::new(position.x as f32, position.y as f32));
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.renderer.resize(width, height)
    }

    pub fn pixel_to_world(&self, pixel: Vec2) -> Vec2 {
        let size = self.window.inner_size();
        let window_size = Vec2::new(size.width as f32, size.height as f32);

        let pixel_uv = pixel / window_size;

        let mut pixel_ndc = pixel_uv * 2.0 - 1.0;
        pixel_ndc.y *= -1.0;

        let aspect_ratio = window_size.y / window_size.x;
        let viewport_size = Vec2::new(self.viewport.width, self.viewport.width * aspect_ratio);

        pixel_ndc * viewport_size * 0.5 + self.viewport.center
    }

    fn resolve_handle(&self, handle: &EntityHandle) -> Option<hecs::Entity> {
        let Some(scene) = &self.scene else { return None; };

        match handle {
            EntityHandle::Raw(entity) => Some(entity.clone()),
            EntityHandle::Label(target_label) => {
                for (entity, (entity_label,)) in scene.ecs_world.query::<(hecs::Entity, (&crate::entity::components::Label,))>().iter() {
                    if entity_label.0 == target_label.as_str() {
                        return Some(entity);
                    }
                }

                None
            }
        }
    }

    fn try_load_scene(&mut self) -> anyhow::Result<()> {
        if let Some(set_filename) = &self.level_set_filename {
            if let Some(level_set) = self.asset_manager.try_load::<LevelSet>(&set_filename, true) {
                self.level_set = Some((&*level_set).clone());
                self.level_set_filename = None;
            }
        }

        if self.current_level.is_none() &&
            let Some(level_set) = &self.level_set {
            if let Some(level) = level_set.levels.get(0) {
                self.current_level = Some(level.clone());
                self.scene_filename = Some(level.clone());
            }
        }

        if let Some(scene_filename) = &self.scene_filename {
            if let Some(scene_template) = self.asset_manager.try_load(&scene_filename, true) {
                self.load_scene_from_template(&scene_template)?;
                self.scene_filename = None;
            }
        }

        Ok(())
    }

    fn next_level(&mut self) -> anyhow::Result<()> {
        let Some(level_set) = &self.level_set else {
            return Ok(());
        };

        let level_index = level_set.levels
            .iter()
            .enumerate()
            .find_map(|l| if l.1 == self.current_level.as_ref().unwrap_or(&String::new()) { Some(l.0+1) } else { None })
            .unwrap_or(0);

        let Some(level) = level_set.levels.get(level_index) else {
            return Ok(());
        };

        self.current_level = Some(level.clone());
        self.scene_filename = Some(level.clone());

        Ok(())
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
                    .rotation(initial_transform.rotation)
                    .linear_damping(1.0)
                    .angular_damping(1.0);

                let (body_handle, collider_handle) = scene.physics_world.insert(body, collider);
                scene.collider_entities.insert(collider_handle.clone(), entity);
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
                    .try_load::<aseprite::AsepriteFile>(filename, true)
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

    fn can_inhabit(&self, entity: hecs::Entity) -> bool {
        use crate::entity::components::{SpriteSensor, LineSensor};
        
        let Some(scene) = &self.scene else {
            return false;
        };

        let mut query = scene.ecs_world.query_one::<(
            Option<&SpriteSensor>,
            Option<&LineSensor>
            )>(entity);

        let Ok((sprite_sensor, line_sensor)) =
            query.get() else {
            log::warn!("tried to inhabit entity with no body");
            return false;
        };

        let mut total_light = Vec3::ZERO;

        if let Some(sensor) = sprite_sensor {
            if let Ok(light) = self.renderer.get_sensor(sensor.id as u64) {
                total_light += light.xyz();
            }
        }

        if let Some(sensor) = line_sensor {
            if let Ok(light) = self.renderer.get_sensor(sensor.id as u64) {
                total_light += light.xyz();
            }
        }

        let total_energy = total_light.dot(Vec3::ONE);

        (sprite_sensor.is_none() && line_sensor.is_none())
            || total_energy >= Player::INHABIT_LIGHT_THRESHOLD
    }

    fn inhabit(&mut self, entity: hecs::Entity) {
        if !self.can_inhabit(entity) {
            return;
        }

        let Some(scene) = &self.scene else {
            return;
        };

        let mut query = scene.ecs_world.query_one::<&RigidBodyHandle>(entity);

        let Ok(body) =
            query.get() else {
            log::warn!("tried to inhabit entity with no body");
            return;
        };

        self.player.inhabited_object = Some((entity, *body));
    }

    fn poll_actions(&mut self, dt: f32) -> anyhow::Result<()> {
        let Some(scene) = &mut self.scene else {
            return Ok(());
        };

        let mut conditions = Vec::new();

        for actions in scene.ecs_world.query_mut::<&mut crate::entity::components::PolledActions>() {
            for (trigger, _) in &mut actions.0 {
                conditions.push(match trigger {
                    crate::entity::components::PolledTrigger::BecomesTrue { condition, previous_state: _ } |
                    crate::entity::components::PolledTrigger::TrueFor { condition, trigger_time: _, triggered: _, elapsed_time: _ } => condition,
                    crate::entity::components::PolledTrigger::EveryFrame => continue,
                }.clone());
            }
        }

        let mut conditions_true = conditions
            .iter().map(|c| self.evaluate_condition(c))
            .collect::<anyhow::Result<Vec<bool>>>()?
            .into_iter();

        let Some(scene) = &mut self.scene else {
            unreachable!()
        };

        for actions in scene.ecs_world.query_mut::<&mut crate::entity::components::PolledActions>() {
            for (trigger, action) in &mut actions.0 {
                match trigger {
                    crate::entity::components::PolledTrigger::BecomesTrue { condition: _, previous_state } => {
                        let current_state = conditions_true.next().expect("condition size mismatch");
                        if current_state && !*previous_state {
                            self.actions_this_frame.push(action.clone());
                        }

                        *previous_state = current_state;
                    },
                    crate::entity::components::PolledTrigger::TrueFor { condition: _, trigger_time, triggered, elapsed_time } => {
                        let current_state = conditions_true.next().expect("condition size mismatch");
                        if current_state {
                            *elapsed_time += dt;
                        } else {
                            *elapsed_time = 0.0;
                            *triggered = false;
                        }
                        if *elapsed_time >= *trigger_time && !*triggered {
                            self.actions_this_frame.push(action.clone());
                            *triggered = true;
                        }
                    },
                    crate::entity::components::PolledTrigger::EveryFrame => {
                        self.actions_this_frame.push(action.clone());
                    }
                }

            }
        }

        Ok(())
    }

    fn do_action(
        &mut self,
        action: &Action,
    ) -> anyhow::Result<()> {
        match action {
            Action::Inhabit(entity_handle) => {
                let Some(entity) = self.resolve_handle(entity_handle) else { return Ok(()); };
                self.inhabit(entity);
            },
            action @ Action::PlaySound { .. } => {
                self.sound_manager.do_action(action)?;
            },
            Action::LoadScene { filename } => {
                self.scene_filename = Some(filename.clone());
            },
            Action::NextLevel => {
                self.next_level()?;
            },
            Action::After(time, action) => {
                let now = self.clock.current_time();
                let act_time = now + time;
                let ins_point = self.after_actions.partition_point(|el| el.0 <= act_time);
                self.after_actions.insert(ins_point, (act_time, action.as_ref().clone()));
            }
            Action::Parallel(actions) => {
                // these happen next frame but it's fine
                self.actions_this_frame.append(&mut actions.clone());
            }
            Action::Once(action, triggered) => {
                // this is nasty
                if !triggered.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    self.actions_this_frame.push(action.as_ref().clone());
                }
            },
            Action::If(condition, then, else_) => {
                if self.evaluate_condition(condition)? { 
                    self.actions_this_frame.push(then.as_ref().clone());
                } else if let Some(else_) = else_ {
                    self.actions_this_frame.push(else_.as_ref().clone());
                }
            }
            Action::AddComponent(entity_handle, component) => {
                if let Some(entity) = self.resolve_handle(entity_handle) {
                    self.add_component_from_template(entity, component)?;
                }
            }
        }
        Ok(())
    }

    fn do_after_actions(&mut self) -> anyhow::Result<()> {
        let now = self.clock.current_time();

        // times are sorted
        let num_actions = self.after_actions.partition_point(|el| el.0 <= now);
        let mut actions: Vec<_> = self.after_actions
            .drain(..num_actions)
            .map(|(_, action)| action)
            .collect();

        self.actions_this_frame.append(&mut actions);

        Ok(())
    }

    fn do_actions(
        &mut self, dt: f32
    ) -> anyhow::Result<()> {
        self.poll_actions(dt)?;
        self.do_after_actions()?;

        for action in std::mem::take(&mut self.actions_this_frame) {
            self.do_action(&action)?;
        }

        Ok(())
    }

    fn sensor_reading_matches(
        reading: Vec4,
        activation: crate::entity::components::SensorActivation
    ) -> bool {
        use crate::entity::components::SensorActivation;
        match activation {
            SensorActivation::Energy(threshold) => {
                let energy = reading.xyz().dot(Vec3::ONE);
                energy > threshold
            }
            SensorActivation::Color { color, energy } => {
                let incoming_light = reading.xyz();
                let incoming_light_length = incoming_light.length();

                if incoming_light_length <= f32::EPSILON {
                    return false;
                }

                let purity = incoming_light.dot(Vec3::from(&color).normalize()) / incoming_light_length;
                let accepted_energy = incoming_light_length * purity;

                purity > Self::REQUIRED_COLOR_SENSOR_PURITY && accepted_energy > energy
            }
        }
    }

    fn evaluate_condition(
        &mut self, condition: &crate::entity::components::Condition
    ) -> anyhow::Result<bool> {
        use crate::entity::components::{Condition, LineSensor, SpriteSensor};
        match condition {
            Condition::Sensor { label, activation } => {
                let Some(scene) = &mut self.scene else {
                    anyhow::bail!("no scene");
                };

                let Some(sensor_entity) = scene.get_entity_by_label(label) else {
                    anyhow::bail!("sensor entity not found");
                };

                let sensor_id = 
                    if let Ok(line_sensor) = scene.ecs_world.query_one::<&LineSensor>(sensor_entity).get() {
                        line_sensor.id
                    } else
                    if let Ok(sprite_sensor) = scene.ecs_world.query_one::<&SpriteSensor>(sensor_entity).get() {
                        sprite_sensor.id
                    } else {
                        anyhow::bail!("entity has no sensor");
                    };

                let reading = self.renderer.get_sensor(sensor_id as u64).unwrap_or(Vec4::ZERO);

                Ok(Self::sensor_reading_matches(reading, activation.clone()))
            }
            Condition::CanInhabit(entity_handle) => {
                let Some(entity) = self.resolve_handle(entity_handle) else {
                    return Ok(false);
                };
                Ok(self.can_inhabit(entity))
            }
            Condition::Hovered(entity_handle) => {
                let Some(entity) = self.resolve_handle(entity_handle) else {
                    return Ok(false);
                };
                let Some(hovered) = self.hovered_entity else {
                    return Ok(false);
                };
                return Ok(entity == hovered);
            }
            Condition::AlwaysOn => Ok(true),
            Condition::AlwaysOff => Ok(false),
            Condition::Not(condition) =>
                Ok(!self.evaluate_condition(condition)?),
                // rust my beloved
            Condition::All(conditions) =>
                Ok(conditions.iter()
                    .map(|condition| self.evaluate_condition(condition))
                    .collect::<anyhow::Result<Vec<bool>>>()?
                    .iter().all(|v| *v)),
            Condition::None(conditions) =>
                Ok(!conditions.iter()
                    .map(|condition| self.evaluate_condition(condition))
                    .collect::<anyhow::Result<Vec<bool>>>()?
                    .iter().any(|v| *v)),

        }
    }

    fn process_click(&mut self) -> anyhow::Result<()> {
        let Some(scene) = &self.scene else {
            return Ok(());
        };
        let world_pos = self.pixel_to_world(self.mouse.position());

        for (collider_handle, click_actions) in scene
            .ecs_world
            .query::<(&ColliderHandle, &crate::entity::components::ClickActions)>()
            .iter()
        {
            let Some(collider) = scene.physics_world.colliders.get(collider_handle.clone()) else {
                anyhow::bail!("no such collider");
            };
            if collider
                .shape()
                .contains_point(collider.position(), world_pos)
            {
                self.actions_this_frame.append(&mut click_actions.0.clone());
            }
        }

        Ok(())
    }

    fn process_hover(&mut self) -> anyhow::Result<()> {
        self.hovered_entity = None;
        let Some(scene) = &self.scene else {
            return Ok(());
        };

        let query_pipeline = scene.physics_world.query_pipeline();
        let world_pos = self.pixel_to_world(self.mouse.position());

        for (collider_handle, _) in query_pipeline.intersect_point(world_pos) {
            if let Some(entity) = scene.collider_entities.get(&collider_handle) {
                self.hovered_entity = Some(*entity);
            } else {
                log::warn!("orphaned collider");
            }
        }

        Ok(())
    }

    fn clear_forces(&mut self) -> anyhow::Result<()> {
        if let Some(scene) = &mut self.scene {
            for (_, body) in scene.physics_world.bodies.iter_mut() {
                body.reset_forces(false);
                body.reset_torques(false);
            }
        }

        Ok(())
    }

    fn process_movement(&mut self) -> anyhow::Result<()> {
        if let Some(scene) = &mut self.scene {
            let x_input = (self.keyboard.is_pressed(KeyCode::KeyD) as i32 - self.keyboard.is_pressed(KeyCode::KeyA) as i32) as f32;
            let y_input = (self.keyboard.is_pressed(KeyCode::KeyW) as i32 - self.keyboard.is_pressed(KeyCode::KeyS) as i32) as f32;

            let r_input = (self.keyboard.is_pressed(KeyCode::KeyE) as i32 - self.keyboard.is_pressed(KeyCode::KeyQ) as i32) as f32;

            self.player.do_move(&mut scene.physics_world, Vec2::new(x_input, y_input), r_input)?;
        }

        Ok(())
    }

    fn check_inhabitant(&mut self, dt: f32) -> anyhow::Result<()> {
        if let Some((inhabited, _)) = self.player.inhabited_object {
            if !self.can_inhabit(inhabited) { // light level too low, start dimming the level
                let mut brightness = self.renderer.brightness();
                brightness += (-brightness) * (1.0 - (-Self::DEATH_DIM_SPEED * dt).exp());
                self.renderer.set_brightness(brightness);
                if brightness < 0.005 { // the player has died
                    self.rebuild_scene()?;
                }
            } else {
                let mut brightness = self.renderer.brightness();
                brightness += (1.0-brightness) * (1.0 - (-Self::DEATH_DIM_SPEED * dt).exp());
                self.renderer.set_brightness(brightness);
            }
        }

        Ok(())
    }

    fn r_eff(shape: SharedShape) -> anyhow::Result<f32> {
        Ok(match shape.as_typed_shape() {
            TypedShape::Ball(Ball { radius }) => radius * (2.0 / 3.0),
            TypedShape::Cuboid(Cuboid { half_extents: e }) => {
                (4.0*e.x*e.x+4.0*e.y*e.y).sqrt() * (1.0 / 3.0)
            }
            TypedShape::Capsule(Capsule { radius, segment }) => {
                (segment.length() * 0.5 + radius) * (2.0 / 3.0)
            }
            
            _ => anyhow::bail!("unknown shape"),
        })
    }

        // apply kinetic friction
    fn apply_friction(&mut self) -> anyhow::Result<()> {
        if let Some(scene) = &mut self.scene {
            for (_, body) in scene.physics_world.bodies.iter_mut() {
                if !body.is_dynamic() {
                    continue;
                }

                let velocity = body.linvel();
                let speed = velocity.length();

                if speed > 0.1 {
                    let force = -velocity.normalize()
                        * Self::MU_K * body.mass();
                    
                    body.add_force(force, true);
                }

                let angular_velocity = body.angvel();
                let angular_speed = angular_velocity.abs();

                let com = body.local_center_of_mass();

                let mut weighted_radius = 0.0;
                let mut total_mass = 0.0;

                for handle in body.colliders() {
                    let collider = scene.physics_world.colliders.get(*handle)
                        .ok_or(anyhow::anyhow!("no such collider"))?;
                    let mass = collider.mass();
                    let offset = collider.position_wrt_parent()
                        .ok_or(anyhow::anyhow!("could not get collider position"))?
                        .translation - com;

                    let shape_radius = Self::r_eff(collider.shared_shape().clone())?;

                    let radius = shape_radius + offset.length();

                    weighted_radius += mass * radius;
                    total_mass += mass;
                }

                let r_eff = weighted_radius / total_mass;

                if angular_speed > 0.1 {
                    let torque = -angular_velocity.signum()
                        * Self::MU_K * r_eff * body.mass() * 0.5;
                    
                    body.add_torque(torque, true);
                }
            }
        }

        Ok(())
    }

    fn update_physics(&mut self, dt: f32) -> anyhow::Result<()> {
        self.apply_friction()?;

        if let Some(scene) = &mut self.scene {
            self.physics_accumulator += dt;

            scene.physics_world.integration_parameters.dt = Self::PHYSICS_DT;
            let mut i = 0;
            while self.physics_accumulator >= Self::PHYSICS_DT && i < 8 {
                scene.physics_world.step();
                self.physics_accumulator -= Self::PHYSICS_DT;
                i += 1;
            }

            self.physics_accumulator %= Self::PHYSICS_DT;

            log::debug!(
            "frame_dt={dt:.4}, accumulator={:.4}, physics_steps={i}",
                self.physics_accumulator,
            );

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

    fn update_viewport(&mut self, dt: f32) -> anyhow::Result<()> {
        if let Some(scene) = &self.scene && let Some((_, body)) = &self.player.inhabited_object {
            let target = scene.physics_world.bodies.get(body.clone()).ok_or(anyhow::anyhow!("cannot find rigidbody"))?.translation();
            self.viewport.center += (target - self.viewport.center) * (1.0 - (-Self::VIEWPORT_SPEED * dt).exp());
        }

        Ok(())
    }

    fn update_doors(&mut self, dt: f32) -> anyhow::Result<()> {
        use crate::entity::components;
        let Some(scene) = &mut self.scene else {
            return Ok(());
        };

        let entities_conditions: Vec<_> =
            scene.ecs_world.query::<(hecs::Entity, &components::Door)>()
            .iter().map(|(entity, door)| {
                (entity, door.active.clone())
            }).collect();

        let cond_evals: Vec<_> =
            entities_conditions.iter()
            .map(|(_, cond)| {
                self.evaluate_condition(&cond)
            }).collect::<Result<_, _>>()?;

        // reacquire scene because it needs to not be borrowed in the block above
        // and doing this lets the compiler drop it after evaluating entities_conditions
        let Some(scene) = &mut self.scene else { unreachable!() };

        for ((entity, _), eval) in entities_conditions.into_iter().zip(cond_evals.into_iter()) {
            let (door, collider) =
                scene.ecs_world.query_one_mut::<(&mut components::Door, Option<&ColliderHandle>)>(entity)?;

            // clearest naming ever
            if let Some(collider) = collider {
                if let Some(collider) = scene.physics_world.colliders.get_mut(*collider) {
                    collider.set_enabled(!eval);
                }
            }

            let target_openness = if eval { 1.0 } else { 0.0 };
            door.openness += (target_openness - door.openness) * (1.0 - (-Self::DOOR_OPEN_SPEED * dt).exp());
        }

        Ok(())
    }

    fn ui_performance(&mut self, ctx: &mut egui::Ui) {
        egui::Window::new("Performance")
            .frame(
                egui::Frame::window(&ctx.style())
                    .inner_margin(egui::Margin::same(6))
                    .corner_radius(4)
            )
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.set_min_width(0.0);
                ui.label(format!("{:.1} FPS", 1.0 / ctx.input(|i| i.stable_dt)));
            });
    }

    fn build_ui(&mut self) -> anyhow::Result<egui::FullOutput> {
        egui_winit::update_viewport_info(&mut self.egui_viewport_info, self.egui_state.egui_ctx(), &self.window, false);
        let mut new_input = self.egui_state.take_egui_input(&self.window);
        new_input.viewports.insert(egui::ViewportId::ROOT, self.egui_viewport_info.clone());

        let output = self.egui_state.egui_ctx().clone().run_ui(new_input, |ctx| {
            self.ui_performance(ctx);
            #[cfg(feature = "editor")]
            self.editor_state.build_ui(ctx);
        });

        self.egui_state.handle_platform_output(&self.window, output.platform_output.clone());

        Ok(output)
    }

    fn end_frame(&mut self) -> anyhow::Result<()> {
        self.mouse.end_frame();
        self.keyboard.end_frame();
        Ok(())
    }

    pub fn update(&mut self) -> anyhow::Result<()> {
        let (time, dt) = self.clock.tick();

        self.try_load_scene()?;
        self.spawn_physics_objects()?;

        if self.mouse.lmb.was_pressed() {
            self.process_click()?;
        }

        if self.keyboard.is_pressed(KeyCode::KeyR) {
            self.rebuild_scene()?;
        }

        self.process_hover()?;

        self.check_inhabitant(dt)?;

        self.clear_forces()?;

        self.process_movement()?;

        self.update_physics(dt)?;
        self.do_actions(dt)?;
        self.update_viewport(dt)?;
        self.renderer.set_time(time);

        self.update_doors(dt)?;

        self.sound_manager.update(&mut self.asset_manager)?;

        self.renderer.egui_output = Some(self.build_ui()?);

        #[cfg(feature = "editor")]
        crate::editor::EditorState::update(self, dt)?;

        self.end_frame()?;

        Ok(())
    }

    pub fn render(&mut self) -> anyhow::Result<()> {
        self.window.request_redraw();

        self.insert_loaded_sprites()?;

        if let Some(scene) = &self.scene {
            self.renderer.set_viewport(&self.viewport);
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
        use crate::assets::ser;
        use crate::entity::components;

        let Some(Scene {
            ecs_world,
            labeled_entities: _,
            collider_entities: _,
            physics_world: _,
        }) = &mut self.scene
        else {
            anyhow::bail!("a scene is required to build a component");
        };

        fn make_handle(ser_handle: &ser::EntityHandle, entity: hecs::Entity) -> EntityHandle {
            match ser_handle {
                ser::EntityHandle::ThisEntity =>
                    EntityHandle::Raw(entity),
                ser::EntityHandle::Label(label) =>
                    EntityHandle::Label(label.clone()),
            }
        }

        fn make_condition(ser_condition: &ser::Condition, entity: hecs::Entity) -> components::Condition {
            use components::Condition::*;
            match ser_condition {
                ser::Condition::Sensor { label, activation } => Sensor {
                    label: label.clone(),
                    activation: activation.clone()
                },
                ser::Condition::CanInhabit(entity_handle) => CanInhabit(make_handle(entity_handle, entity)),
                ser::Condition::Hovered(entity_handle) => Hovered(make_handle(entity_handle, entity)),
                ser::Condition::AlwaysOn => AlwaysOn,
                ser::Condition::AlwaysOff => AlwaysOff,
                ser::Condition::Not(condition) => Not(Box::new(make_condition(condition, entity))),
                ser::Condition::All(conditions) => All(conditions.into_iter().map(|c| make_condition(c, entity)).collect()),
                ser::Condition::None(conditions) => None(conditions.into_iter().map(|c| make_condition(c, entity)).collect()),
            }
        }

        // nested function bad however idc
        fn make_action(asset_manager: &mut AssetManager, action: &ser::Action, entity: hecs::Entity) -> Action {
            match action {
                ser::Action::Inhabit(handle) => {
                    Action::Inhabit(make_handle(handle, entity))
                },
                ser::Action::PlaySound { filename, channel, priority } => {
                    // start sound load
                    let _: Option<Arc<StaticSoundData>> =
                        asset_manager.try_load(filename, true);
                    Action::PlaySound {
                        filename: filename.clone(),
                        channel: channel.clone(), priority: *priority,
                        sound: None,
                        handle: None,
                    }
                }
                ser::Action::LoadScene { filename } => {
                    // start scene load
                    let _: Option<Arc<crate::assets::ser::Scene>> =
                        asset_manager.try_load(filename, true);
                    Action::LoadScene {
                        filename: filename.clone(),
                    }
                }
                ser::Action::NextLevel =>
                    Action::NextLevel,
                ser::Action::After { time, act } => {
                    Action::After(*time, Box::new(make_action(asset_manager, &act, entity)))
                }
                ser::Action::Parallel(actions) => {
                    Action::Parallel(actions.into_iter()
                        .map(|action| make_action(asset_manager, action, entity))
                        .collect())
                }
                ser::Action::Once(action) => {
                    Action::Once(Box::new(make_action(asset_manager, action, entity)), Arc::new(AtomicBool::new(false)))
                }
                ser::Action::If(condition, then, else_) => {
                    Action::If(make_condition(condition, entity),
                        Box::new(make_action(asset_manager, then, entity)),
                        else_.as_ref().map_or(None, |e| Some(Box::new(make_action(asset_manager, e.as_ref(), entity)))))
                }
                ser::Action::AddComponent(entity_handle, component) => {
                    Action::AddComponent(make_handle(entity_handle, entity), component.as_ref().clone())
                }
            }
        }

        match component {
            Label(str) => {
                ecs_world.insert_one(entity, components::Label(str.clone()))?;
            }
            Sprite { filename } => {
                // start loading the file
                self.asset_manager
                    .try_load::<aseprite::AsepriteFile>(filename, true);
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
                    match body_type {
                        ser::BodyType::Fixed => rapier2d::prelude::RigidBodyType::Fixed,
                        ser::BodyType::Dynamic => rapier2d::prelude::RigidBodyType::Dynamic,
                    }
            }
            LockAxes { x, y } => {
                let mut component = Self::ensure_component::<RigidBodyBuilder>(ecs_world, entity)?;
                *component = component.clone().enabled_translations(!x, !y);
            }
            LockRotation => {
                let mut component = Self::ensure_component::<RigidBodyBuilder>(ecs_world, entity)?;
                *component = component.clone().lock_rotations();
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

            Trigger { on, act } => {
                let action = make_action(&mut self.asset_manager, act, entity.clone());
                match on {
                    ser::Trigger::Clicked => {
                        Self::ensure_component::<components::ClickActions>(ecs_world, entity)?.0.push(action);
                    },
                    ser::Trigger::SceneLoad => {
                        Self::ensure_component::<components::SceneLoadActions>(ecs_world, entity)?.0.push(action);
                    },
                    ser::Trigger::BecomesTrue(condition) => {
                        Self::ensure_component::<components::PolledActions>(ecs_world, entity)?.0
                            .push((components::PolledTrigger::BecomesTrue {
                                condition: make_condition(condition, entity),
                                previous_state: false },
                                action));
                    },
                    ser::Trigger::TrueFor { condition, time } => {
                        Self::ensure_component::<components::PolledActions>(ecs_world, entity)?.0
                            .push((components::PolledTrigger::TrueFor {
                                condition: make_condition(condition, entity),
                                trigger_time: *time,
                                triggered: false,
                                elapsed_time: 0.0 },
                                action));
                    },
                    ser::Trigger::EveryFrame => {
                        Self::ensure_component::<components::PolledActions>(ecs_world, entity)?.0
                            .push((components::PolledTrigger::EveryFrame, action));
                    }
                }
            }

            Light(kind, color) => {
                let color = Vec3::from(color);
                match kind {
                    ser::LightKind::Area { width } => {
                        ecs_world.insert_one(entity,
                            components::AreaLight { width: *width, color })?;
                    }
                    ser::LightKind::Spot { half_angle } => {
                        ecs_world.insert_one(entity,
                            components::SpotLight { half_angle: *half_angle, color })?;
                    }
                    ser::LightKind::Point => {
                        ecs_world.insert_one(entity,
                            components::SpotLight { half_angle: 180.0, color })?;
                    },
                    ser::LightKind::Laser => {
                        ecs_world.insert_one(entity,
                            components::AreaLight{ width: 1.0, color })?;
                    },
                };
            }

            Tint(color) => {
                ecs_world.insert_one(entity,
                    components::Tint { color: Vec3::from(color) })?;
            }
            Glow(color) => {
                ecs_world.insert_one(entity,
                    components::Glow { color: Vec3::from(color) })?;
            }

            SpriteSensor => {
                self.sensor_count += 1;
                ecs_world.insert_one(entity, components::SpriteSensor { id: self.sensor_count })?;
            }
            
            LineSensor { width } => {
                self.sensor_count += 1;
                ecs_world.insert_one(entity, components::LineSensor { width: *width, id: self.sensor_count })?;
            }

            Door { width, active } => {
                ecs_world.insert_one(entity, components::Door {
                    width: *width,
                    active: make_condition(&active, entity),
                    openness: 0.0,
                })?;
            }

            InitialTransform(transform) => {
                ecs_world.insert_one(entity, transform.clone())?;
            }
        }

        Ok(())
    }

    pub fn add_entity_from_template(
        &mut self,
        template: &crate::assets::ser::EntityTemplate,
    ) -> anyhow::Result<Vec<hecs::Entity>> {
        if self.scene.is_none() {
            anyhow::bail!("a scene is required to add an entity");
        }

        use crate::assets::ser::EntityTemplate;

        match template {
            EntityTemplate::EntityTemplate { templates, components } => {
                if templates.len() > 0 {
                    anyhow::bail!("template was not resolved at load time");
                }

                let entity = self.get_scene_mut().unwrap().ecs_world.spawn(());

                for component in &*components {
                    self.add_component_from_template(entity, component)?;
                }

                Ok(vec![entity])
            }
            EntityTemplate::EntityArrayTemplate { entity: array_template, count, offset } => {
                let mut out_entities = Vec::with_capacity(*count as usize);
                if *count == 0 {
                    return Ok(out_entities);
                }
                for i in 0..*count {
                    let entities = self.add_entity_from_template(array_template)?;
                    for entity in entities {
                        let mut transform = Self::ensure_component::<Transform>(&mut self.get_scene_mut().unwrap().ecs_world, entity)?;
                        for _ in 0..i {
                            transform.apply(offset);
                        }
                        out_entities.push(entity);
                    }
                }

                Ok(out_entities)
            }
        }

    }

    pub fn load_scene_from_template(
        &mut self,
        template: &crate::assets::ser::Scene,
    ) -> anyhow::Result<()> {
        self.scene_template = Some(template.clone());
        self.scene = Some(Scene {
            ecs_world: hecs::World::new(),
            labeled_entities: std::collections::HashMap::new(),
            collider_entities: std::collections::HashMap::new(),
            physics_world: PhysicsWorld::new(),
        });

        self.actions_this_frame.clear();
        self.after_actions.clear();
        self.hovered_entity = None;
        self.sound_manager.stop_all()?;

        // recreate the sound manager so web audio can start after an interaction
        if cfg!(target_arch = "wasm32") {
            self.sound_manager = SoundManager::new()?;
        }

        self.player = Player::new();
        self.viewport = Viewport {
            center: Vec2::new(512.0, 512.0),
            width: 256.0, // might store default viewport in scene
        };
        self.renderer.set_brightness(1.0);

        self.get_scene_mut().unwrap().physics_world.gravity = Vec2::ZERO;

        for entity_template in &template.entities {
            self.add_entity_from_template(entity_template)?;
        }

        let mut all_actions = Vec::new();
        for actions in self.get_scene().unwrap().ecs_world.query::<&crate::entity::components::SceneLoadActions>().iter() {
            all_actions.append(&mut actions.0.clone());
        }
        self.actions_this_frame.append(&mut all_actions);
        self.renderer.clear_light_map();

        Ok(())
    }

    pub fn rebuild_scene(&mut self) -> anyhow::Result<()> {
        if let Some(scene_template) = self.scene_template.clone() {
            self.load_scene_from_template(&scene_template)?;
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
