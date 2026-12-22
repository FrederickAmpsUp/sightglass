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
    #[derive(Default)]
    pub struct ConditionTrueActions(
        pub Vec<(Condition, bool, crate::engine::Action)>);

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

    pub use crate::assets::ser::{Condition, SensorActivation};
} // mod components
