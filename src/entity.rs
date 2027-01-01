// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

pub mod components {
    pub struct Label(pub String);
    pub struct SpriteLoading {
        pub filename: String,
    }
    pub type Actions = Vec<crate::engine::Action>;
    #[derive(Default)]
    pub struct ClickActions(pub Actions);
    #[derive(Default)]
    pub struct SceneLoadActions(pub Actions);

    pub enum PolledTrigger {
        BecomesTrue {
            condition: Condition,
            previous_state: bool,
        },
        TrueFor {
            condition: Condition,
            trigger_time: f32,
            triggered: bool,
            elapsed_time: f32,
        },
        EveryFrame,
    }

    #[derive(Default)]
    pub struct PolledActions(
        pub Vec<(PolledTrigger, crate::engine::Action)>);

    pub struct AreaLight {
        pub width: f32,
        pub color: glam::Vec3
    }
    pub struct SpotLight {
        pub half_angle: f32,
        pub color: glam::Vec3
    }

    pub struct SpriteSensor {
        pub id: u32,
    }

    pub struct LineSensor {
        pub id: u32,
        pub width: f32,
    }

    #[derive(Clone)]
    pub struct Door {
        pub width: f32,
        pub active: Condition,
        pub openness: f32,
    }

    pub struct Tint {
        pub color: glam::Vec3
    }

    pub struct Glow {
        pub color: glam::Vec3
    }

    #[derive(Clone)]
    pub enum Condition {
        Sensor {
            label: String,
            activation: SensorActivation,
        },
        CanInhabit(crate::engine::EntityHandle),
        Hovered(crate::engine::EntityHandle),
        AlwaysOn,
        AlwaysOff,
        Not(Box<Condition>),
        All(Vec<Condition>),
        None(Vec<Condition>),
    }

    pub use crate::assets::ser::SensorActivation;
} // mod components
