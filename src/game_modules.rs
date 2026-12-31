mod a11y;
mod audio;
mod movie_stream;
mod bindings;
mod dualscreen;
mod file_lock;
mod fonts;
mod render;
mod settings;
mod updates;
mod expansion_ui;
mod tomoyo_after;
mod ui;
mod title_lettering;
mod window_size;
mod runtime;
#[cfg(any(target_os = "android", test))]
mod touch;

#[cfg(target_os = "android")]
mod android_bridge;
#[cfg(target_os = "android")]
mod android_updates;
