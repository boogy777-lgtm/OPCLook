#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(windows)]
    let _com_security = opclook_engine::initialize_com_security();
    opclook::rune_ui::run();
}
