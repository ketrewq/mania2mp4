fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    // The UI is embedded into the app at compile time.
    println!("cargo:rerun-if-changed=../frontend/build/index.html");
    if std::env::var("CARGO_CFG_WINDOWS").is_ok() {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/icon.ico");
        resource.set("ProductName", "mania2mp4");
        resource.set("FileDescription", "osu!mania replay to mp4");
        resource
            .compile()
            .expect("embedding the Windows icon failed");
    }
}
