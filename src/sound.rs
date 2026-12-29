use std::{collections::HashMap, sync::{Arc, Mutex}};

use kira::{AudioManager, AudioManagerSettings, sound::{PlaybackState, static_sound::{StaticSoundData, StaticSoundHandle}}};

use crate::engine;

struct Channel {
    priority: u32,
    playing: Option<Arc<Mutex<StaticSoundHandle>>>,
}

pub struct SoundManager {
    audio_manager: AudioManager,
    actions: Vec<engine::Action>,

    channels: HashMap<String, Channel>,
    global_sounds: Vec<Arc<Mutex<StaticSoundHandle>>>,
}

impl SoundManager {
    pub fn new() -> anyhow::Result<Self> {
        Ok(Self {
            audio_manager: AudioManager::new(AudioManagerSettings::default())?,
            actions: Vec::new(),
            channels: HashMap::new(),
            global_sounds: Vec::new(),
        })
    }

    pub fn do_action(&mut self, action: &engine::Action) -> anyhow::Result<()> {

        self.actions.push(action.clone());
        Ok(())
    }

    pub fn update(&mut self, asset_manager: &mut crate::assets::AssetManager) -> anyhow::Result<()> {
        self.actions.retain_mut(|action| {
            if let engine::Action::PlaySound { filename, channel: channel_name, priority, sound, handle } = action {
                if sound.is_none() {
                    if let Some(loaded_sound) = asset_manager.try_load::<StaticSoundData>(filename, true) {
                        *sound = Some((&*loaded_sound).clone());
                    }
                }

                let overridden = {
                    if let Some(channel_name) = channel_name {
                        if let Some(channel) = self.channels.get(channel_name) {
                            channel.priority > *priority
                                // a sound is playing, does it have a higher priority?
                        } else {
                            false // no sound is playing in the channel
                        }
                    } else {
                        false // global channel
                    }
                };

                if !overridden && handle.is_none() &&
                    let Some(sound) = sound {
                    match self.audio_manager.play(sound.clone()) {
                        Ok(sound_handle) => {
                            let sound_handle = Arc::new(Mutex::new(sound_handle));
                            *handle = Some(sound_handle.clone());
                            if let Some(channel_name) = channel_name {

                                if let Some(Channel { priority: _, playing: Some(old_sound) }) = 
                                self.channels.insert(channel_name.clone(),
                                    Channel {
                                        priority: *priority,
                                        playing: Some(sound_handle.clone())
                                    }) {
                                    if let Ok(mut old_sound) = old_sound.lock() {
                                        old_sound.stop(kira::Tween::default());
                                    }
                                }
                            } else {
                                self.global_sounds.push(sound_handle.clone());
                            }
                        }
                        Err(e) => {
                            log::error!("Failed to play sound {filename}: {e}");
                            return false;
                        }
                    }
                }

                if let Some(handle) = handle
                    && let Ok(handle_lock) = handle.lock()
                    && handle_lock.state() == PlaybackState::Stopped {
                    if let Some(channel_name) = channel_name {
                        if let Some(channel) = self.channels.get_mut(channel_name) 
                        && let Some(playing) = channel.playing.as_ref()
                        && Arc::ptr_eq(playing, &handle) {
                            channel.priority = 0;
                            channel.playing = None;
                        }
                    }

                    if let Some((i, _)) = self.global_sounds.iter().enumerate().find(|(_, sound)| Arc::ptr_eq(sound, handle)) {
                        self.global_sounds.remove(i);
                    }
                    return false;
                }

                true
            } else {
                log::warn!("bad action submitted to SoundManager");
                false
            }
        });

        Ok(())
    }

    pub fn stop_all(&mut self) -> anyhow::Result<()> {
        for (_, channel) in self.channels.iter() {
            if let Some(sound) = &channel.playing
            && let Ok(mut sound) = sound.lock() {
                sound.stop(kira::Tween::default());
            }
        }

        for sound in self.global_sounds.iter() {
            if let Ok(mut sound) = sound.lock() {
                sound.stop(kira::Tween::default());
            }
        }

        self.channels.clear();
        self.global_sounds.clear();
        self.actions.clear();

        Ok(())
    }
}
