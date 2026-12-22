// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::{path::PathBuf, sync::{Mutex, Arc}};

use crate::{assets::{ser::Scene, AssetManager}, gui::{Gui, DragValueExpr}};
use egui_file_dialog::FileDialog;
use async_channel::{Sender, Receiver};
use glam::Vec2;
use winit::keyboard::KeyCode;

pub struct EditorState {
    pub scene: Arc<Mutex<Option<Scene>>>,

    scene_tx: Sender<Scene>,
    scene_rx: Receiver<Scene>,

    asset_manager: AssetManager,

    load_dialog: FileDialog,
    save_dialog: FileDialog,

    viewport: crate::viewport::Viewport,
    viewport_speed: f32,
    viewport_move: bool,

    live: bool,
}

impl EditorState {
    pub fn new(asset_manager: AssetManager) -> Self {
        let (scene_tx, scene_rx) = async_channel::bounded(1);

        Self {
            scene: Arc::new(Mutex::new(None)),
            asset_manager,
            scene_tx, scene_rx,
            load_dialog: FileDialog::new(),
            save_dialog: FileDialog::new(),
            viewport: crate::viewport::Viewport { center: Vec2::new(512.0, 512.0), width: 256.0 },
            viewport_speed: 16.0,
            viewport_move: true,
            live: false,
        }
    }

    fn load(&mut self, file: PathBuf) {
        let Some(filepath) = file.to_str() else {
            return;
        };
        let move_filepath = filepath.to_string();
        let move_scene = self.scene.clone();
        let move_asset_manager = self.asset_manager.clone();

        crate::future::spawn_task(async move {
            if let Ok(scene) =
                move_asset_manager.get_or_load::<crate::assets::ser::Scene>(&move_filepath, false).await {
                *move_scene.lock().unwrap() = Some((&*scene).clone());
                
            }
        });
    }

    fn save(&mut self, file: PathBuf) {
        let Some(scene) = &*self.scene.lock().unwrap() else {
            return;
        };

        if let Ok(ron_str) = ron::to_string(scene) {
            if let Err(e) = std::fs::write(file, &ron_str) {
                log::error!("Failed to write scene: {}", e);
            }
        } else {
            log::error!("Failed to serialize RON");
        }
    }

    fn rebuild(&mut self) {
        let Some(mut move_scene) = self.scene.lock().unwrap().clone() else {
            return;
        };
        let move_asset_manager = self.asset_manager.clone();
        let move_scene_tx = self.scene_tx.clone();

        crate::future::spawn_task(async move {
            let futures: Vec<_> = move_scene.entities.iter_mut()
                .map(async |entity| {
                    entity.resolve_dependencies(&move_asset_manager.inner(), true).await
                }).collect();

            if let Err(e) = futures::future::try_join_all(futures).await {
                log::error!("error while rebuilding scene: {}", e);
                return;
            }

            if let Err(_) = move_scene_tx.send(move_scene).await {
                log::error!("could not send rebuild scene");
            }
        });
    }

    pub fn build_ui(&mut self, ctx: &egui::Ui) {
        egui::Window::new("Editor")
            .show(ctx, |ui| {
                ui.vertical(|ui| {
                    egui::Grid::new("Editor controls")
                        .show(ui, |ui| {
                            if ui.button("📁 Load").clicked() {
                                self.load_dialog.pick_file();
                            }
                            self.load_dialog.update(ui);

                            if let Some(file) = self.load_dialog.take_picked() {
                                self.load(file);
                            }

                            if ui.button("Rebuild scene").clicked() {
                                self.rebuild();
                            }

                            ui.end_row();
                            if ui.button("📁 Save").clicked() {
                                self.save_dialog.save_file()
                            }
                            self.save_dialog.update(ui);
                            
                            if let Some(file) = self.save_dialog.take_picked() {
                                self.save(file);
                            }

                            if ui.button("+ New").clicked() {
                                *self.scene.lock().unwrap() = Some(Scene::default());
                            }

                            ui.end_row();

                            ui.checkbox(&mut self.live, "Live mode");

                            ui.end_row();
                            ui.label("Viewport");
                            ui.end_row();
                            ui.label("Center");
                            self.viewport.center.ui(ui);
                            ui.end_row();
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(&mut self.viewport.width)
                                .speed(1.0)
                                .range(1.0..=1024.0)
                                .prefix("Width ")
                                .suffix("px"),
                                None));
                            ui.add(DragValueExpr::from_drag_value(
                                egui::DragValue::new(&mut self.viewport_speed)
                                .speed(1.0)
                                .range(1.0..=1024.0)
                                .prefix("Speed ")
                                .suffix("px/s"),
                                None));
                            ui.end_row();
                            ui.checkbox(&mut self.viewport_move, "Move with WASD");
                        });
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .show(ui, |ui| {
                            if let Some(scene) = &mut *self.scene.lock().unwrap() {
                                scene.ui(ui);
                            }
                        });
                });
        });
    }

    pub fn update(engine: &mut crate::engine::Engine, dt: f32) -> anyhow::Result<()> {
        if engine.mouse.lmb.was_pressed() {
            let mouse_px = engine.mouse.position();
            let mouse_world = engine.pixel_to_world(mouse_px);

            let tile = (mouse_world / 16.0).round() * 16.0;

            engine.egui_state.egui_ctx().copy_text(
                format!("{} {}", tile.x, tile.y));

            log::info!("{} {}", tile.x, tile.y);
        }

        let lf = engine.keyboard.is_pressed(KeyCode::KeyA);
        let rt = engine.keyboard.is_pressed(KeyCode::KeyD);
        let dn = engine.keyboard.is_pressed(KeyCode::KeyS);
        let up = engine.keyboard.is_pressed(KeyCode::KeyW);

        let self_ = &mut engine.editor_state;
        if self_.live {
            self_.rebuild();
        }

        if let Ok(built_scene) = self_.scene_rx.try_recv() {
            engine.load_scene_from_template(&built_scene)?;
        }

        let self_ = &mut engine.editor_state;
        let dx = (f32::from(rt) - f32::from(lf)) * self_.viewport_speed * dt;
        let dy = (f32::from(up) - f32::from(dn)) * self_.viewport_speed * dt;

        if self_.viewport_move {
            self_.viewport.center += Vec2::new(dx, dy);
        }

        engine.viewport = self_.viewport;
        
        if engine.mouse.lmb.was_pressed() {
            let mouse_px = engine.mouse.position();
            let mouse_world = engine.pixel_to_world(mouse_px);

            let tile = (mouse_world / 16.0).round() * 16.0;

            engine.egui_state.egui_ctx().copy_text(
                format!("{} {}", tile.x, tile.y));

            log::info!("{} {}", tile.x, tile.y);
        }

        Ok(())
    }
}
