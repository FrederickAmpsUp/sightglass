// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

#[repr(C)]
#[derive(Copy, Clone, Default, Serialize, Deserialize, bytemuck::Pod, bytemuck::Zeroable, Debug)]
#[serde(default)]
pub struct Transform {
    pub position: glam::Vec2,
    pub rotation: f32,
}

impl Transform {
    pub const IDENTITY: Self = Self {
        position: glam::Vec2::ZERO,
        rotation: 0.0,
    };

    pub fn apply(&mut self, other: &Transform) {
        self.position += other.position;
        self.rotation += other.rotation;
    }
}

impl crate::gui::Gui for Transform {
    fn ui(&mut self, ui: &mut egui::Ui) {
        egui::Grid::new("Transform grid")
            .show(ui, |ui| {
            ui.label("Position");
            self.position.ui(ui);
            ui.end_row();
            ui.label("Rotation");
            ui.add(crate::gui::DragValueExpr::from_drag_value(
                egui::DragValue::new(&mut self.rotation)
                .range(-std::f32::consts::TAU..=std::f32::consts::TAU)
                .speed(0.1), None));
        });
    }
}
