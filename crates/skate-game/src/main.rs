// User 10-29: no console window with the game (closing it closed the game); logs still reach crash_report's pipes and
// any file a script redirects them to. The test harness needs its console.
#![cfg_attr(not(test), windows_subsystem = "windows")]
// The game itself, shared with the aux bins (custom_models_main.rs, multiplayer_main.rs): an included file can't carry
// the inner attribute above (BUILD-AUX).
include!("main_body.rs");
