mod host;
static GLOBAL_STATE: std::sync::Mutex<()> = std::sync::Mutex::new(());
#[allow(dead_code)]
pub fn global_state_lock() -> std::sync::MutexGuard<'static, ()> {
    GLOBAL_STATE
        .lock()
        .unwrap_or_else(|error| error.into_inner())
}
