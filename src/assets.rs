// SPDX-FileCopyrightText: 2026 Frederick Ziola
//
// SPDX-License-Identifier: GPL-3.0-only

use std::{
    any::{Any, TypeId},
    collections::{HashMap, HashSet},
    sync::Arc,
};

use anyhow::anyhow;
use futures::lock::Mutex;

pub mod ser {
    use crate::transform::Transform;
    use rapier2d::prelude::*;
    use serde::{Deserialize, Serialize};
    use std::sync::Arc;

    #[derive(Serialize, Deserialize, Clone, Default)]
    #[serde(default)]
    pub struct Scene {
        pub entities: Vec<EntityTemplate>,
    }

    #[derive(Serialize, Deserialize, Clone)]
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

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub enum Component {
        Label(String),

        Sprite { filename: String },

        // physics stuff
        CollisionShape(CollisionShape),

        RigidBodyType(RigidBodyType),
        LockAxes { x: bool, y: bool },
        LockRotation,

        Friction(f32),
        Bounciness(f32),

        Density(f32),
        Damping { linear: f32, angular: f32 },

        Trigger { on: Trigger, act: Action },

        Light(LightKind, Color),

        SpriteSensor,
        LineSensor { width: f32 },

        Door { width: f32, active: Condition },

        InitialTransform(Transform),
    }

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub enum Condition {
        Sensor {
            label: String,
            activation: SensorActivation,
        },
        AlwaysOn,
        AlwaysOff
    }

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub enum SensorActivation {
        Energy(f32),
        Color {
            color: Color,
            energy: f32
        }
    }

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub enum LightKind {
        Area { width: f32 },
        Spot { half_angle: f32 },
        Point,
        Laser
    }

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub struct Color {
        r: f32, g: f32, b: f32
    }

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub enum Trigger {
        SceneLoad,
        Clicked
    }

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub enum Action {
        Inhabit(EntityHandle),
        LoadScene { filename: String },
    }

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub enum EntityHandle {
        ThisEntity,
        Label(String),
    }

    #[derive(Serialize, Deserialize, Clone, Debug)]
    pub enum CollisionShape {
        Ball { radius: f32 },
        Cuboid { half_width: f32, half_height: f32 },
        CapsuleX { half_height: f32, radius: f32 },
        CapsuleY { half_height: f32, radius: f32 },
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

    impl super::FromAssets for Scene {
        fn from_assets<'a>(
            asset_manager: &'a super::AssetManagerInner,
            filename: &'a str,
        ) -> super::AssetFuture<'a, Self> {
            Box::pin(async move {
                let bytes = super::load_asset(filename).await?;

                let mut ser_self: Self = ron::from_str(str::from_utf8(&bytes)?)?;

                for entity in &mut ser_self.entities {
                    entity.resolve_dependencies(asset_manager).await?;
                }

                Ok(ser_self)
            })
        }
    }

    impl EntityTemplate {
        fn resolve_dependencies<'a>(
            &'a mut self,
            asset_manager: &'a super::AssetManagerInner,
        ) -> super::AssetFuture<'a, ()> {
            Box::pin(async {
                match self {
                    EntityTemplate::EntityTemplate {
                        templates,
                        components,
                    } => {
                        let mut component_idx = 0;
                        for template_filename in &mut *templates {
                            // TODO: cycle detection, maybe
                            let ser_template: Arc<Self> = asset_manager.get_or_load(template_filename).await?;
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
                                    asset_manager.get_or_load(&filename).await?;
                            }
                        }

                        Ok(())
                    },
                    EntityTemplate::EntityArrayTemplate { entity, count: _, offset: _ } => {
                        entity.resolve_dependencies(asset_manager).await
                    },
                }
            })
        }
    }

    impl super::FromAssets for EntityTemplate {
        fn from_assets<'a>(
            asset_manager: &'a super::AssetManagerInner,
            filename: &'a str,
        ) -> super::AssetFuture<'a, Self> {
            Box::pin(async move {
                let bytes = super::load_asset(filename).await?;
                // TODO: detect magic string and load binary
                let mut ser_self: Self = ron::from_str(str::from_utf8(&bytes)?)?;
                ser_self.resolve_dependencies(asset_manager).await?;
                Ok(ser_self)
            })
        }
    }

    impl super::FromAssets for aseprite::AsepriteFile {
        fn from_assets<'a>(
            _asset_manager: &'a super::AssetManagerInner,
            filename: &'a str,
        ) -> super::AssetFuture<'a, Self> {
            Box::pin(async move {
                let bytes = super::load_asset(filename).await?;
                Ok(aseprite::AsepriteFile::from_reader(&bytes[..])?)
            })
        }
    }
} // mod ser

pub struct AssetManagerInner {
    assets: Mutex<HashMap<(TypeId, String), Arc<dyn Any + Send + Sync>>>,
    active_loads: Mutex<HashSet<(TypeId, String)>>,
}

impl AssetManagerInner {
    pub fn new() -> Self {
        Self {
            assets: Mutex::new(HashMap::new()),
            active_loads: Mutex::new(HashSet::new()),
        }
    }

    pub async fn get_or_load<T: 'static + FromAssets>(
        &self,
        filename: &str,
    ) -> anyhow::Result<Arc<T>> {
        log::info!("load {}", filename);

        let type_id = TypeId::of::<T>();
        let key = (type_id, filename.to_string());

        {
            let cache = self.assets.lock().await;
            if let Some(gen_asset) = cache.get(&key) {
                match gen_asset.clone().downcast::<T>() {
                    Ok(asset) => {
                        return Ok(asset);
                    }
                    Err(_) => unreachable!("item insert as (TypeId::of::<T>(), ...) is of type T"),
                }
            }
        }

        let asset = T::from_assets(self, filename).await?;

        let asset_arc = Arc::new(asset);
        let gen_asset_arc = Arc::clone(&asset_arc) as Arc<dyn Any + Send + Sync>;

        let mut cache = self.assets.lock().await;
        cache.insert(key.clone(), gen_asset_arc);

        log::info!("finished {}", filename);

        Ok(asset_arc)
    }

    pub fn try_load<T: 'static + FromAssets>(self: &Arc<Self>, filename: &str) -> Option<Arc<T>> {
        let type_id = TypeId::of::<T>();
        let key = (type_id, filename.to_string());

        if let Some(cache) = self.assets.try_lock() {
            if let Some(gen_asset) = cache.get(&key) {
                match gen_asset.clone().downcast::<T>() {
                    Ok(asset) => {
                        return Some(asset);
                    }
                    Err(_) => unreachable!("item insert as (TypeId::of::<T>(), ...) is of type T"),
                }
            }
        }

        // if we are already loading the asset we must wait
        if !self.active_loads.try_lock()?.insert(key.clone()) {
            return None;
        }

        let this = self.clone();
        let move_filename = filename.to_owned();
        crate::future::spawn_task(async move {
            if let Err(e) = this.get_or_load::<T>(&move_filename).await {
                log::error!("error while loading asset {}: {}", &move_filename, e);
            } else {
                // block retries on fail
                // TODO: make this more sophisticated
                this.active_loads.lock().await.remove(&key);
            }
        });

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
    ) -> anyhow::Result<Arc<T>> {
        self.inner.get_or_load(filename).await
    }

    pub fn try_load<T: 'static + FromAssets>(&self, filename: &str) -> Option<Arc<T>> {
        self.inner.try_load(filename)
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
        asset_manager: &'a AssetManagerInner,
        filename: &'a str,
    ) -> AssetFuture<'a, Self>;
}

#[cfg(not(target_arch = "wasm32"))]
pub async fn load_asset(filename: &str) -> anyhow::Result<Vec<u8>> {
    let exe_path = std::env::current_exe()?;
    let exe_dir = exe_path
        .parent()
        .ok_or_else(|| anyhow!("Executable has no parent directory"))?;

    let asset_path = exe_dir.join("assets").join(filename);

    Ok(std::fs::read(&asset_path)?)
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
