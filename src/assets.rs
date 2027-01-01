// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::{
    any::{Any, TypeId},
    collections::HashMap,
    sync::Arc,
};

use anyhow::anyhow;
use std::sync::Mutex;

pub mod ser {
    use crate::{gui::{Gui, DragValueExpr}, transform::Transform};
    use kira::sound::static_sound::StaticSoundData;
use rapier2d::prelude::*;
    use serde::{Deserialize, Serialize};
    use std::sync::Arc;
    use strum::{EnumIter, IntoEnumIterator, IntoStaticStr};

    #[derive(Serialize, Deserialize, Clone, Default)]
    #[serde(default)]
    pub struct LevelSet {
        pub levels: Vec<String>
    }

    #[derive(Serialize, Deserialize, Clone, Default)]
    #[serde(default)]
    pub struct Scene {
        pub entities: Vec<EntityTemplate>,
    }

    impl Gui for Scene {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                ui.heading("Scene");
                ui.indent("scene_indent", |ui| {
                    self.entities.ui(ui);
                });
            });
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone)]
    pub enum EntityTemplate {
        EntityTemplate {
            #[serde(default)]
            templates: Vec<String>, // ser files containing other GameObjectTemplates
            #[serde(default)]
            components: Vec<Component>,
        },
        EntityArrayTemplate {
            entity: Box<EntityTemplate>,
            count: u32,
            offset: Transform,
        }
    }

    impl Gui for EntityTemplate {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("EntityTemplate variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });

                ui.indent("EntityTemplate fields", |ui| {
                    match self {
                        Self::EntityTemplate { templates, components } => {
                            ui.label("Templates");
                            templates.ui(ui);
                            ui.label("Components");
                            components.ui(ui);
                        }
                        Self::EntityArrayTemplate { entity, count, offset } => {
                            ui.label("Template Entity");
                            entity.ui(ui);
                            egui::Grid::new("EntityArrayTemplate props").show(ui, |ui| {
                                ui.label("Count");
                                ui.add(DragValueExpr::from_drag_value(
                                    egui::DragValue::new(count)
                                    .range(0..=1024), None));
                                ui.end_row();
                                ui.label("Offset");
                                offset.ui(ui);
                            });
                        }
                    }
                });
            });
        }
    }

    impl Default for EntityTemplate {
        fn default() -> Self {
            Self::EntityTemplate {
                templates: Vec::new(),
                components: Vec::new()
            }
        }
    }
    
    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug)]
    pub enum Component {
        Label(String),

        Sprite { filename: String },

        // physics stuff
        CollisionShape(CollisionShape),

        RigidBodyType(BodyType),
        LockAxes { x: bool, y: bool },
        LockRotation,

        Friction(f32),
        Bounciness(f32),

        Density(f32),
        Damping { linear: f32, angular: f32 },

        Trigger { on: Trigger, act: Action },

        Light(LightKind, Color),
        Tint(Color),
        Glow(Color),

        SpriteSensor,
        LineSensor { width: f32 },

        Door { width: f32, active: Condition },

        InitialTransform(Transform),
    }

    impl Default for Component {
        fn default() -> Self {
            Self::Label(String::new())
        }
    }

    impl Gui for Component {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("Component variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });

                ui.indent("Component fields", |ui| {
                    match self {
                        Component::Label(label) => label.ui(ui),
                        Component::Sprite { filename } => {
                            ui.horizontal(|ui| {
                                ui.label("Filename");
                                filename.ui(ui);
                            });
                        },
                        Component::CollisionShape(collision_shape) => collision_shape.ui(ui),
                        Component::RigidBodyType(body_type) => body_type.ui(ui),
                        Component::LockAxes { x, y } => {
                            ui.horizontal(|ui| {
                                ui.checkbox(x, "Lock X");
                                ui.checkbox(y, "Lock Y");
                            });
                        },
                        Component::LockRotation => {},
                        Component::Friction(friction) => {
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(friction)
                                .range(0.0..=1.0)
                                .prefix("Friction "), None));
                        }
                        Component::Bounciness(bounciness) => {
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(bounciness)
                                .range(0.0..=1.0)
                                .prefix("Bounciness "), None));
                        }
                        Component::Density(density) => {
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(density)
                                .range(0.0..=1_000_000.0)
                                .prefix("Density ")
                                .suffix("g/px²"), None));
                        }
                        Component::Damping { linear, angular } => {
                            ui.horizontal(|ui| {
                                ui.add(DragValueExpr::from_drag_value(
                                    egui::DragValue::new(linear)
                                    .range(0.0..=1.0)
                                    .prefix("Linear "), None));
                                ui.add(DragValueExpr::from_drag_value(
                                    egui::DragValue::new(angular)
                                    .range(0.0..=1.0)
                                    .prefix("Angular "), None));
                            });
                        }
                        Component::Trigger { on, act } => {
                            ui.vertical(|ui| {
                                on.ui(ui);
                                act.ui(ui);
                            });
                        },
                        Component::Light(light_kind, color) => {
                            ui.vertical(|ui| {
                                light_kind.ui(ui);
                                color.ui(ui);
                            });
                        },
                        Component::Tint(color) => {
                            color.ui(ui);
                        }
                        Component::Glow(color) => {
                            color.ui(ui);
                        }
                        Component::SpriteSensor => {},
                        Component::LineSensor { width } => {
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(width)
                                .range(0.0..=1024.0)
                                .prefix("Width ")
                                .suffix("px"), None));
                        }
                        Component::Door { width, active } => {
                            ui.vertical(|ui| {
                                ui.add(DragValueExpr::from_drag_value(
                                    egui::DragValue::new(width)
                                    .range(0.0..=1024.0)
                                    .prefix("Width ")
                                    .suffix("px"), None));
                                active.ui(ui);
                            });
                        },
                        Component::InitialTransform(transform) => transform.ui(ui),
                    }
                });
            });
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug, Default)]
    pub enum Condition {
        Sensor {
            label: String,
            activation: SensorActivation,
        },
        CanInhabit(EntityHandle),
        Hovered(EntityHandle),
        AlwaysOn,
        #[default]
        AlwaysOff,
        Not(Box<Condition>),
        All(Vec<Condition>),
        None(Vec<Condition>),
    }

    impl Gui for Condition {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("Condition variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });

                ui.indent("Condition fields", |ui| {
                    match self {
                        Condition::Sensor { label, activation } => {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Label");
                                    label.ui(ui);
                                });
                                activation.ui(ui);
                            });
                        },
                        Condition::CanInhabit(entity_handle) => {
                            entity_handle.ui(ui);
                        },
                        Condition::Hovered(entity_handle) => {
                            entity_handle.ui(ui);
                        },
                        Condition::AlwaysOn => {}
                        Condition::AlwaysOff => {}
                        Condition::Not(condition) => {
                            condition.ui(ui);
                        },
                        Condition::All(conditions) => {
                            conditions.ui(ui);
                        },
                        Condition::None(conditions) => {
                            conditions.ui(ui);
                        },
                    }
                });
            });
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug)]
    pub enum SensorActivation {
        Energy(f32),
        Color {
            color: Color,
            energy: f32
        }
    }

    impl Gui for SensorActivation {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("SensorActivation variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });

                ui.indent("SensorActivation fields", |ui| {
                    match self {
                        SensorActivation::Energy(energy) => {
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(energy)
                                .range(0.0..=1_000_000.0)
                                .prefix("Energy "), None));
                        },
                        SensorActivation::Color { color, energy } => {
                            ui.vertical(|ui| {
                                color.ui(ui);
                                ui.add(DragValueExpr::from_drag_value(
                                    egui::DragValue::new(energy)
                                    .range(0.0..=1_000_000.0)
                                    .prefix("Energy "), None));
                            });
                        }
                    }
                });
            });
        }
    }

    impl Default for SensorActivation {
        fn default() -> Self {
            Self::Energy(1.0)
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug, Default)]
    pub enum LightKind {
        Area { width: f32 },
        Spot { half_angle: f32 },
        #[default]
        Point,
        Laser
    }

    impl Gui for LightKind {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("LightKind variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });

                ui.indent("SensorActivation fields", |ui| {
                    match self {
                        LightKind::Area { width } => {
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(width)
                                .range(0.0..=1024.0)
                                .prefix("Width ")
                                .suffix("px"), None));
                        }
                        LightKind::Spot { half_angle } => {
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(half_angle)
                                .range(0.0..=std::f32::consts::PI)
                                .prefix("Half Angle "), None));
                        }
                        LightKind::Point => {},
                        LightKind::Laser => {},
                    }
                });
            });
        }
    }

    #[derive(Serialize, Deserialize, Clone, Debug, Default)]
    pub struct Color {
        pub r: f32, pub g: f32, pub b: f32
    }

    impl Gui for Color {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.horizontal(|ui| {
                ui.label("RGB");
                ui.add(DragValueExpr::from_drag_value(
                    egui::DragValue::new(&mut self.r)
                    .range(0.0..=1_000_000.0), None));
                ui.add(DragValueExpr::from_drag_value(
                    egui::DragValue::new(&mut self.g)
                    .range(0.0..=1_000_000.0), None));
                ui.add(DragValueExpr::from_drag_value(
                    egui::DragValue::new(&mut self.b)
                    .range(0.0..=1_000_000.0), None));
            });
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug, Default)]
    pub enum Trigger {
        #[default]
        SceneLoad,
        Clicked,
        BecomesTrue(Condition),
        TrueFor { condition: Condition, time: f32 },
        EveryFrame,
    }

    impl Gui for Trigger {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("Trigger variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });
                ui.indent("Trigger fields", |ui| {
                    match self {
                        Trigger::SceneLoad => {},
                        Trigger::Clicked => {},
                        Trigger::BecomesTrue(condition) => {
                            condition.ui(ui);
                        },
                        Trigger::TrueFor { condition, time } => {
                            ui.vertical(|ui| {
                                ui.add(DragValueExpr::from_drag_value(
                                    egui::DragValue::new(time)
                                    .prefix("Time ")
                                    .suffix("s")
                                    .range(0.0..=1_000_000.0), None));
                                condition.ui(ui);
                            });
                        },
                        Trigger::EveryFrame => {}
                    }
                });
            });
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug)]
    pub enum Action {
        Inhabit(EntityHandle),
        PlaySound {
            filename: String,
            #[serde(default)]
            channel: Option<String>,
            #[serde(default)]
            priority: u32,
        },
        LoadScene { filename: String },
        NextLevel,
        After {
            time: f32,
            act: Box<Action>,
        },
        Parallel(Vec<Action>),
        Once(Box<Action>),
        If(Condition, Box<Action>, Option<Box<Action>>),
        AddComponent(EntityHandle, Box<Component>),
    }

    impl Gui for Action {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("Action variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });

                ui.indent("Action fields", |ui| {
                    match self {
                        Action::Inhabit(entity_handle) => entity_handle.ui(ui),
                        Action::PlaySound { filename, channel, priority } => {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Filename");
                                    filename.ui(ui);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Channel");
                                    channel.ui(ui);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Priority");
                                    ui.add(egui::DragValue::new(priority)
                                        .range(0..=u32::MAX));
                                });
                            });
                        },
                        Action::LoadScene { filename } => {
                            ui.horizontal(|ui| {
                                ui.label("Filename");
                                filename.ui(ui);
                            });
                        },
                        Action::NextLevel => {},
                        Action::After { time, act } => {
                            ui.vertical(|ui| {
                                ui.add(DragValueExpr::from_drag_value(egui::DragValue::new(time)
                                    .range(0.0..=1_000_000.0)
                                    .prefix("After ")
                                    .suffix("s"), None));
                                act.ui(ui);
                            });
                        }
                        Action::Parallel(actions) => {
                            actions.ui(ui);
                        }
                        Action::Once(action) => {
                            action.ui(ui);
                        }
                        Action::If(condition, then, else_) => {
                            ui.vertical(|ui| {
                                condition.ui(ui);
                                ui.label("Then");
                                then.ui(ui);
                                ui.label("Else");
                                else_.ui(ui);
                            });
                        }
                        Action::AddComponent(entity_handle, component) => {
                            ui.vertical(|ui| {
                                entity_handle.ui(ui);
                                component.ui(ui);
                            });
                        }
                    }
                });
            });
        }
    }

    impl Default for Action {
        fn default() -> Self {
            Self::Inhabit(EntityHandle::default())
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug, Default)]
    pub enum EntityHandle {
        #[default]
        ThisEntity,
        Label(String),
    }
    impl Gui for EntityHandle {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("EntityHandle variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });

                ui.indent("EntityHandle fields", |ui| {
                    match self {
                        EntityHandle::ThisEntity => {}
                        EntityHandle::Label(label) => {
                            ui.horizontal(|ui| {
                                ui.label("Label");
                                label.ui(ui);
                            });
                        }
                    }
                });
            });
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug, Default)]
    pub enum BodyType {
        #[default]
        Fixed,
        Dynamic
    }
    impl Gui for BodyType {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("BodyType variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });
            });
        }
    }

    #[derive(EnumIter, IntoStaticStr, Serialize, Deserialize, Clone, Debug)]
    pub enum CollisionShape {
        Ball { radius: f32 },
        Cuboid { half_width: f32, half_height: f32 },
        CapsuleX { half_height: f32, radius: f32 },
        CapsuleY { half_height: f32, radius: f32 },
    }
    impl Gui for CollisionShape {
        fn ui(&mut self, ui: &mut egui::Ui) {
            ui.vertical(|ui| {
                let current_name: &'static str = (&*self).into();

                egui::ComboBox::from_id_salt("CollisionShape variant")
                    .selected_text(current_name)
                    .show_ui(ui, |ui| {
                        for variant in Self::iter() {
                            let is_selected =
                                std::mem::discriminant(self)
                                == std::mem::discriminant(&variant);

                            let label: &'static str = (&variant).into();

                            if ui.selectable_label(is_selected, label).clicked() {
                                *self = variant;
                            }
                        }
                    });

                ui.indent("CollisionShape fields", |ui| {
                    match self {
                        CollisionShape::Ball { radius } => {
                            ui.add(DragValueExpr::from_drag_value(egui::DragValue::new(radius)
                                .range(0.0..=1024.0)
                                .prefix("Radius ")
                                .suffix("px"), None));
                        }
                        CollisionShape::Cuboid { half_width, half_height } => {
                            ui.horizontal(|ui| {
                                ui.add(DragValueExpr::from_drag_value(egui::DragValue::new(half_width)
                                    .range(0.0..=1024.0)
                                    .prefix("Half-Width ")
                                    .suffix("px"), None));
                                ui.add(DragValueExpr::from_drag_value(egui::DragValue::new(half_height)
                                    .range(0.0..=1024.0)
                                    .prefix("Half-Height ")
                                    .suffix("px"), None));
                            });
                        }
                        CollisionShape::CapsuleX { half_height, radius } => {
                            ui.horizontal(|ui| {
                                ui.add(DragValueExpr::from_drag_value(egui::DragValue::new(half_height)
                                    .range(0.0..=1024.0)
                                    .prefix("Half-Width ")
                                    .suffix("px"), None));
                                ui.add(DragValueExpr::from_drag_value(egui::DragValue::new(radius)
                                    .range(0.0..=1024.0)
                                    .prefix("Radius ")
                                    .suffix("px"), None));
                            });
                        }
                        CollisionShape::CapsuleY { half_height, radius } => {
                            ui.horizontal(|ui| {
                                ui.add(DragValueExpr::from_drag_value(egui::DragValue::new(half_height)
                                    .range(0.0..=1024.0)
                                    .prefix("Half-Height ")
                                    .suffix("px"), None));
                                ui.add(DragValueExpr::from_drag_value(egui::DragValue::new(radius)
                                    .range(0.0..=1024.0)
                                    .prefix("Radius ")
                                    .suffix("px"), None));
                            });
                        }
                    }
                });
            });
        }
    }

    impl Default for CollisionShape {
        fn default() -> Self {
            Self::Ball{ radius: 1.0 }
        }
    }

    impl From<CollisionShape> for rapier2d::prelude::SharedShape {
        fn from(shape: CollisionShape) -> Self {
            use rapier2d::prelude::SharedShape;

            match shape {
                CollisionShape::Ball { radius } => SharedShape::ball(radius),

                CollisionShape::Cuboid {
                    half_width,
                    half_height,
                } => SharedShape::cuboid(half_width, half_height),

                CollisionShape::CapsuleX {
                    half_height,
                    radius,
                } => SharedShape::capsule_x(half_height, radius),

                CollisionShape::CapsuleY {
                    half_height,
                    radius,
                } => SharedShape::capsule_y(half_height, radius),
            }
        }
    }

    impl From<&Color> for Vec3 {
        fn from(color: &Color) -> Self {
            Self {
                x: color.r, y: color.g, z: color.b
            }
        }
    }

    impl super::FromAssets for LevelSet {
        fn from_assets<'a>(
            _asset_manager: &'a Arc<super::AssetManagerInner>,
            filename: &'a str,
            _recurse: bool,
        ) -> super::AssetFuture<'a, Self> {
            Box::pin(async move {
                // could maybe cache scene loads here
                let bytes = super::load_asset(filename).await?;
                Ok(ron::from_str(str::from_utf8(&bytes)?)?)
            })
        }
    }

    impl super::FromAssets for Scene {
        fn from_assets<'a>(
            asset_manager: &'a Arc<super::AssetManagerInner>,
            filename: &'a str,
            recurse: bool,
        ) -> super::AssetFuture<'a, Self> {
            Box::pin(async move {
                let bytes = super::load_asset(filename).await?;

                let mut ser_self: Self = ron::from_str(str::from_utf8(&bytes)?)?;

                for entity in &mut ser_self.entities {
                    if recurse {
                        entity.resolve_dependencies(asset_manager, recurse).await?;
                    }
                }

                Ok(ser_self)
            })
        }
    }

    impl EntityTemplate {
        pub fn resolve_dependencies<'a>(
            &'a mut self,
            asset_manager: &'a Arc<super::AssetManagerInner>,
            recurse: bool,
        ) -> super::AssetFuture<'a, ()> {
            Box::pin(async move {
                match self {
                    EntityTemplate::EntityTemplate {
                        templates,
                        components,
                    } => {
                        let mut component_idx = 0;
                        for template_filename in &mut *templates {
                            // TODO: cycle detection, maybe
                            let ser_template: Arc<Self> = asset_manager.get_or_load(template_filename, recurse).await?;
                            let EntityTemplate::EntityTemplate { templates: _, components: ser_components } = ser_template.as_ref() else {
                                anyhow::bail!("imported template must be EntityTemplate");
                            };
                            components.splice(
                                component_idx..component_idx,
                                ser_components.iter().cloned(),
                            );
                            component_idx += ser_components.len();
                        }
                        templates.clear();

                        // cache all sprites
                        for component in &mut *components {
                            if let Component::Sprite { filename } = component {
                                let _: Arc<aseprite::AsepriteFile> =
                                    asset_manager.get_or_load(&filename, recurse).await?;
                            }
                        }

                        Ok(())
                    },
                    EntityTemplate::EntityArrayTemplate { entity, count: _, offset: _ } => {
                        entity.resolve_dependencies(asset_manager, recurse).await
                    },
                }
            })
        }
    }

    impl super::FromAssets for EntityTemplate {
        fn from_assets<'a>(
            asset_manager: &'a Arc<super::AssetManagerInner>,
            filename: &'a str,
            recurse: bool,
        ) -> super::AssetFuture<'a, Self> {
            Box::pin(async move {
                let bytes = super::load_asset(filename).await?;
                // TODO: detect magic string and load binary
                let mut ser_self: Self = ron::from_str(str::from_utf8(&bytes)?)?;
                if recurse {
                    ser_self.resolve_dependencies(asset_manager, recurse).await?;
                }
                Ok(ser_self)
            })
        }
    }

    impl super::FromAssets for aseprite::AsepriteFile {
        fn from_assets<'a>(
            _asset_manager: &'a Arc<super::AssetManagerInner>,
            filename: &'a str,
            _recurse: bool,
        ) -> super::AssetFuture<'a, Self> {
            Box::pin(async move {
                let bytes = super::load_asset(filename).await?;
                Ok(aseprite::AsepriteFile::from_reader(&bytes[..])?)
            })
        }
    }

    impl super::FromAssets for StaticSoundData {
        fn from_assets<'a>(
            _asset_manager: &'a Arc<super::AssetManagerInner>,
            filename: &'a str,
            _recurse: bool,
        ) -> super::AssetFuture<'a, Self>
        {
            Box::pin(async move {
                let bytes = super::load_asset(filename).await?;
                Ok(StaticSoundData::from_cursor(std::io::Cursor::new(&bytes))?)
            })
        }
    }
} // mod ser

#[allow(unused_imports)]
use futures::future::{BoxFuture, LocalBoxFuture, Shared, FutureExt};

type ErasedAsset = Arc<dyn Any + Send + Sync>;
#[cfg(target_arch = "wasm32")]
type InFlightFuture = Shared<LocalBoxFuture<'static, Result<ErasedAsset, String>>>;
#[cfg(not(target_arch = "wasm32"))]
type InFlightFuture = Shared<BoxFuture<'static, Result<ErasedAsset, String>>>;

pub struct AssetManagerInner {
    assets: Mutex<HashMap<(TypeId, String), ErasedAsset>>,
    in_flight: Mutex<HashMap<(TypeId, String), InFlightFuture>>,
}

impl AssetManagerInner {
    pub fn new() -> Self {
        Self {
            assets: Mutex::new(HashMap::new()),
            in_flight: Mutex::new(HashMap::new()),
        }
    }

    fn downcast_asset<T: Any + Send + Sync + 'static>(erased: ErasedAsset) -> anyhow::Result<Arc<T>> {
        match erased.downcast::<T>() {
            Ok(d) => Ok(d),
            Err(_) => Err(anyhow::anyhow!("failed to downcast asset"))
        }
    }

    pub async fn get_or_load<T: 'static + FromAssets>(
        self: &Arc<Self>,
        filename: &str,
        recurse: bool,
    ) -> anyhow::Result<Arc<T>> {
        log::info!("load {}", filename);

        let type_id = TypeId::of::<T>();
        let key = (type_id, filename.to_string());

        {
            let cache = self.assets.lock().unwrap();
            if let Some(gen_asset) = cache.get(&key) {
                return Self::downcast_asset(gen_asset.clone());
            }
        }

        let future = {
            let mut in_flight = self.in_flight.lock().unwrap();
            if let Some(existing) = in_flight.get(&key) {
                existing.clone()
            } else {
                let this = self.clone();
                let move_key = key.clone();
                let move_filename = filename.to_string();

                let fut = async move {
                    let result = T::from_assets(&this, &move_filename, recurse)
                        .await
                        .map(|asset| Arc::new(asset) as ErasedAsset)
                        .map_err(|e| {
                        format!("{}", e)
                    });

                    if let Ok(asset) = &result {
                        let mut cache = this.assets.lock().unwrap();
                        cache.insert(move_key.clone(), asset.clone());
                    }

                    this.in_flight.lock().unwrap().remove(&move_key);

                    log::info!("finished {}", move_filename);

                    result
                };

                #[cfg(not(target_arch = "wasm32"))]
                let fut_boxed_shared = fut.boxed().shared();
                #[cfg(target_arch = "wasm32")]
                let fut_boxed_shared = fut.boxed_local().shared();

                in_flight.insert(key, fut_boxed_shared.clone());
                fut_boxed_shared
            }
        };

        let erased = future.await.map_err(|e| anyhow::anyhow!(e))?;
        Self::downcast_asset(erased)
    }

    pub fn try_load<T: 'static + FromAssets>(self: &Arc<Self>, filename: &str, recurse: bool) -> Option<Arc<T>> {
        let type_id = TypeId::of::<T>();
        let key = (type_id, filename.to_string());

        {
            let cache = self.assets.lock().unwrap();
            if let Some(gen_asset) = cache.get(&key) {
                return Self::downcast_asset(gen_asset.clone()).ok()
            }
        }


        let already_loading = self.in_flight.lock().unwrap().contains_key(&key);

        if !already_loading {
            let this = self.clone();
            let move_filename = filename.to_owned();
            crate::future::spawn_task(async move {
                if let Err(e) = this.get_or_load::<T>(&move_filename, recurse).await {
                    log::error!("error while loading asset {}: {}", &move_filename, e);
                }
            });
        }

        None
    }
}

#[derive(Clone)]
pub struct AssetManager {
    inner: Arc<AssetManagerInner>,
}

impl AssetManager {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(AssetManagerInner::new()),
        }
    }

    pub async fn get_or_load<T: 'static + FromAssets>(
        &self,
        filename: &str,
        recurse: bool,
    ) -> anyhow::Result<Arc<T>> {
        self.inner.get_or_load(filename, recurse).await
    }

    pub fn try_load<T: 'static + FromAssets>(&self, filename: &str, recurse: bool) -> Option<Arc<T>> {
        self.inner.try_load(filename, recurse)
    }

    pub fn inner(&self) -> Arc<AssetManagerInner> {
        self.inner.clone()
    }
}

// the future must be Send on native and !Send on web
#[cfg(target_arch = "wasm32")]
type AssetFuture<'a, T> = std::pin::Pin<Box<dyn futures::Future<Output = anyhow::Result<T>> + 'a>>;

#[cfg(not(target_arch = "wasm32"))]
type AssetFuture<'a, T> =
    std::pin::Pin<Box<dyn futures::Future<Output = anyhow::Result<T>> + Send + 'a>>;

pub trait FromAssets: Sized + Send + Sync {
    fn from_assets<'a>(
        asset_manager: &'a Arc<AssetManagerInner>,
        filename: &'a str,
        recurse: bool,
    ) -> AssetFuture<'a, Self>;
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn load_asset(filename: &str) -> anyhow::Result<Vec<u8>> {
    let filename = std::path::Path::new(filename);

    let filepath = if filename.is_absolute() {
        filename.to_path_buf()
    } else {
        std::env::current_exe()?
            .parent()
            .ok_or_else(|| anyhow!("Executable has no parent directory"))?
            .join("assets")
            .join(filename)
    };

    Ok(std::fs::read(filepath)?)
}

#[cfg(target_arch = "wasm32")]
pub async fn load_asset(filename: &str) -> anyhow::Result<Vec<u8>> {
    use gloo_net::http::Request;

    let url = format!("assets/{}", filename.trim_start_matches("/"));

    let response = Request::get(&url).send().await?;

    if !response.ok() {
        return Err(anyhow!(
            "HTTP Error {} while fetching {}",
            response.status(),
            url
        ));
    }

    Ok(response.binary().await?)
}
