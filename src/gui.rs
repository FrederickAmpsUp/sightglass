// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

pub trait Gui {
    fn ui(&mut self, ui: &mut egui::Ui) -> ();
}

impl<T: Gui + Default> Gui for Vec<T> {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.vertical(|ui| {
            let mut to_remove = None;

            for (i, item) in self.iter_mut().enumerate() {
                ui.push_id(i, |ui| {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::TOP), |ui| {
                        item.ui(ui);
                        
                        if ui.button("X").clicked() {
                            to_remove = Some(i);
                        }
                    });
                });
            }

            if let Some(to_remove) = to_remove {
                self.remove(to_remove);
            }

            if ui.button("+ Add").clicked() {
                self.push(T::default());
            }
        });
    }
}

impl<T: Gui + Default> Gui for Option<T> {
    fn ui(&mut self, ui: &mut egui::Ui) -> () {
        ui.vertical(|ui| {
            let mut is_some = self.is_some();
            
            ui.checkbox(&mut is_some, "Set");

            if is_some {
                if !self.is_some() {
                    *self = Some(T::default());
                }

                self.as_mut().unwrap().ui(ui);
            } else {
                *self = None;
            }
        });
    }
}

impl<T: Gui> Gui for Box<T> {
    fn ui(&mut self, ui: &mut egui::Ui) -> () {
        self.as_mut().ui(ui)
    }
}

impl Gui for String {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::TextEdit::singleline(self));
    }
}

impl Gui for glam::Vec2 {
    fn ui(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let x = ui.add(DragValueExpr::new(&mut self.x, None));
            let y = ui.add(DragValueExpr::new(&mut self.y, None));

            let focused = x.has_focus() || y.has_focus() || x.hovered() || y.hovered();

            if focused {
                let pasted = ui.input(|i| {
                    i.events.iter().find_map(|event| {
                        if let egui::Event::Paste(text) = event {
                            Some(text.clone())
                        } else {
                            None
                        }
                    })
                });

                if let Some(text) = pasted {
                    let components: Vec<f32> = text
                        .split(|c: char| !c.is_numeric() && c != '.' && c != '-')
                        .filter_map(|s| s.parse().ok())
                        .collect();

                    if components.len() >= 2 {
                        self.x = components[0];
                        self.y = components[1];
                    }
                }
            }
        });
    }
}

//https://docs.rs/egui_drag_value_expr/0.1.1/src/egui_drag_value_expr/lib.rs.html#1-73
//https://github.com/cvhammond/egui_drag_value_expr
use rhai::{Dynamic, Engine, Scope};

/// A widget that allows the user to edit a f64 value using a drag slider and a text field.
/// The text field allows the user to enter an expression that will be evaluated by a Rhai
/// expression-only Engine instance.
pub struct DragValueExpr<'a> {
    scope: Option<&'a Scope<'a>>,
    drag_value: egui::DragValue<'a>,
}

impl<'a> DragValueExpr<'a> {
    /// Create a new DragValueExpr from a mutable reference to a f64 and an optional Scope.
    pub fn new(value: &'a mut f32, scope: Option<&'a Scope>) -> Self {
        Self {
            scope,
            drag_value: egui::DragValue::new(value).update_while_editing(false),
        }
    }

    /// Create a new DragValueExpr from a DragValue and an optional Scope.
    pub fn from_drag_value(drag_value: egui::DragValue<'a>, scope: Option<&'a Scope>) -> Self {
        Self { scope, drag_value: drag_value.update_while_editing(false) }
    }

    pub fn default_scope<'b>() -> rhai::Scope<'b> {
        let mut scope = rhai::Scope::new();
        scope.push("pi", std::f64::consts::PI);
        scope.push("tile", 16.0f64);

        scope
    }
}

impl<'a> egui::Widget for DragValueExpr<'a> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        ui.add(self.drag_value.custom_parser(|s| {
            let engine = Engine::new();
            let mut scope = match self.scope {
                Some(scope) => scope.clone(),
                None => Scope::new(),
            };
            scope.extend(Self::default_scope().iter());
            let result = engine.eval_expression_with_scope::<Dynamic>(&mut scope, s);
            match result {
                Ok(result) => {
                    if result.is::<f64>() {
                        Some(result.cast::<f64>())
                    } else if result.is::<i64>() {
                        Some(result.cast::<i64>() as f64)
                    } else if result.is::<f32>() {
                        Some(result.cast::<f32>() as f64)
                    } else {
                        None
                    }
                }
                Err(err) => {
                    log::error!("error while evaluating field: {}", err);
                    None
                }
            }
        }))
    }
}
