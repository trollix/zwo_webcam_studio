mod camera;

use std::path::Path;

fn main() {
    println!("ZWO Camera Studio v{}", env!("CARGO_PKG_VERSION"));

    #[cfg(target_os = "macos")]
    let sdk = "vendor/zwo/macos-arm64/libASICamera2.dylib";

    #[cfg(target_os = "linux")]
    let sdk = "vendor/zwo/linux-arm64/libASICamera2.so";

    #[cfg(target_os = "windows")]
    let sdk = "vendor/zwo/windows-amd64/ASICamera2.dll";

    if let Err(error) = camera::zwo::probe(Path::new(sdk)) {
        eprintln!("SDK error: {error}");
        std::process::exit(1);
    }
}
