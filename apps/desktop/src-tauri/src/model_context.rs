use tauri::Emitter;

#[tauri::command]
pub async fn set_model_context<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    model_id: String,
    context_tokens: u64,
) -> Result<u64, String> {
    let paths = crate::runtime_paths::resolve().map_err(|error| error.to_string())?;
    let saved = tauri::async_runtime::spawn_blocking(move || {
        codypendent_runtime::model_context::set_local_context_tokens(
            &paths.data_dir.join("models.toml"),
            &codypendent_protocol::ModelId(model_id),
            context_tokens,
        )
        .map_err(|error| error.to_string())
    })
    .await
    .map_err(|error| error.to_string())??;
    let _ = app.emit("model-catalog-updated", ());
    Ok(saved)
}
