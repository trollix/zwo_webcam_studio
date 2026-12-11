use libloading::{Library, Symbol};
use std::error::Error;
use std::ffi::{CStr, c_char, c_int};
use std::path::Path;

pub fn probe(path: &Path) -> Result<(), Box<dyn Error>> {
    unsafe {
        let lib = Library::new(path)?;

        let get_count: Symbol<unsafe extern "C" fn() -> c_int> =
            lib.get(b"ASIGetNumOfConnectedCameras\0")?;

        let get_version: Symbol<unsafe extern "C" fn() -> *const c_char> =
            lib.get(b"ASIGetSDKVersion\0")?;

        let count = get_count();
        let version = get_version();

        if version.is_null() {
            return Err("Invalid SDK version".into());
        }

        println!("ZWO SDK: {}", CStr::from_ptr(version).to_string_lossy());
        println!("Connected cameras: {}", count);
    }

    Ok(())
}
