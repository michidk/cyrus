//! Script properties are read and written through public script property dispatch.

mod support;

#[path = "script_properties/action_flag.rs"]
mod action_flag;
#[path = "script_properties/action_time.rs"]
mod action_time;
#[path = "script_properties/action_word.rs"]
mod action_word;
#[path = "script_properties/ai_delay.rs"]
mod ai_delay;
#[path = "script_properties/ai_mode.rs"]
mod ai_mode;
#[path = "script_properties/ai_type.rs"]
mod ai_type;
#[path = "script_properties/arms_time.rs"]
mod arms_time;
#[path = "script_properties/disable_script.rs"]
mod disable_script;
#[path = "script_properties/extra_time.rs"]
mod extra_time;
#[path = "script_properties/last_collide.rs"]
mod last_collide;
#[path = "script_properties/last_collide_count.rs"]
mod last_collide_count;
#[path = "script_properties/last_direction.rs"]
mod last_direction;
#[path = "script_properties/move_counter.rs"]
mod move_counter;
#[path = "script_properties/origin.rs"]
mod origin;
#[path = "script_properties/origin_accum.rs"]
mod origin_accum;
#[path = "script_properties/origin_time.rs"]
mod origin_time;
#[path = "script_properties/panic_group.rs"]
mod panic_group;
#[path = "script_properties/sflags.rs"]
mod sflags;
#[path = "script_properties/surface.rs"]
mod surface;
