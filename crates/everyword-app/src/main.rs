//! Desktop entry point for `everyword`.

fn main() -> Result<(), parallax::platform::Error> {
    #[cfg(not(any(target_os = "android", target_family = "wasm")))]
    env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,everyword_app=info"),
    )
    .init();

    parallax::run(|cx| {
        everyword_app::launch(cx);
        everyword_app::open_window(cx);
    })
}
