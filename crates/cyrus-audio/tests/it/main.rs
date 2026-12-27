//! Integration tests of cyrus-audio, linked as one binary.

mod backend_queue;
mod backend_resampling;
mod browser_scheduling;
#[path = "../support/sound_callers.rs"]
mod callers;
mod digital_service;
mod disabled_audio;
mod examine_speech;
mod installed_audio_decode;
mod music_persistence;
mod music_restoration;
mod restore_bindings;
mod sample_playback_snapshot;
mod silent_audio;
mod sound;
mod surface_sounds;
mod torch_checkpoint;
mod transport_persistence;
mod world_sound_lifecycle;
