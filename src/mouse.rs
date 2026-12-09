// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use glam::Vec2;

#[derive(Default)]
pub struct ButtonState {
    is_pressed: bool,
    was_pressed: bool,
    was_released: bool,
}

impl ButtonState {
    pub fn update(&mut self, is_pressed: bool) {
        if self.is_pressed ^ is_pressed {
            self.is_pressed = !self.is_pressed;
            if is_pressed {
                self.was_pressed = true;
            } else {
                self.was_released = true;
            }
        }
    }

    pub fn end_frame(&mut self) {
        self.was_pressed = false;
        self.was_released = false;
    }

    pub fn is_pressed(&self) -> bool {
        self.is_pressed
    }
    pub fn was_pressed(&self) -> bool {
        self.was_pressed
    }
    pub fn was_released(&self) -> bool {
        self.was_released
    }
}

#[derive(Default)]
pub struct MouseState {
    position: Vec2,
    pub lmb: ButtonState,
    pub rmb: ButtonState,
}

impl MouseState {
    pub fn set_position(&mut self, position: Vec2) {
        self.position = position;
    }

    pub fn position(&self) -> Vec2 {
        self.position
    }

    pub fn end_frame(&mut self) {
        self.lmb.end_frame();
        self.rmb.end_frame();
    }
}
