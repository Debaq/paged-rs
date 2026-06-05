fn main() {
    // Solo escanea tauri.conf.json / genera contexto cuando se construye el binario
    // (feature `app`). Como dependencia lib esto se salta: sin scan, sin fallo.
    if std::env::var_os("CARGO_FEATURE_APP").is_some() {
        tauri_build::build();
    }
}
