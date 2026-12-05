// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    #[cfg(target_os = "linux")]
    {
        // Evita ventanas en negro/parpadeo de WebKitGTK con NVIDIA + Wayland;
        // respeta el valor si el usuario ya lo definió.
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
        }
    }

    // 2. Ejecuta la aplicación
    client_lib::run()
}
