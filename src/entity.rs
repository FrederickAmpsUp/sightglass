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
} // mod components
