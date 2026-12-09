// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::collections::HashSet;
use winit::keyboard::KeyCode;

pub struct KeyboardState {
    down: HashSet<KeyCode>,
    pressed: HashSet<KeyCode>,
    released: HashSet<KeyCode>,
}

impl KeyboardState {
    pub fn new() -> Self {
        Self {
            down: HashSet::new(),
            pressed: HashSet::new(),
            released: HashSet::new(),
        }
    }

    pub fn update(&mut self, code: KeyCode, is_pressed: bool) {
        if is_pressed {
            self.down.insert(code);
            self.pressed.insert(code);
        } else {
            self.down.remove(&code);
            self.released.insert(code);
        }
    }

    pub fn end_frame(&mut self) {
        self.pressed.clear();
        self.released.clear();
    }

    pub fn is_pressed(&self, code: KeyCode) -> bool {
        self.down.contains(&code)
    }

    pub fn was_pressed(&self, code: KeyCode) -> bool {
        self.pressed.contains(&code)
    }

    pub fn was_released(&self, code: KeyCode) -> bool {
        self.released.contains(&code)
    }
}
