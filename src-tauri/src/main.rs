#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(all(target_os = "windows", not(debug_assertions)))]
    celestial_lib::ensure_windows_admin_or_relaunch();

    celestial_lib::run()
}
