fn main() {
    #[cfg(windows)]
    {
        let handle = std::thread::Builder::new()
            .name("syntra-main".to_string())
            .stack_size(16 * 1024 * 1024)
            .spawn(syntra_cli::run)
            .expect("spawn syntra main thread");
        if let Err(payload) = handle.join() {
            std::panic::resume_unwind(payload);
        }
    }
    #[cfg(not(windows))]
    {
        syntra_cli::run();
    }
}
