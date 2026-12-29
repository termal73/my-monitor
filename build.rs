fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    {
        // Las DLL se buscan solo en System32, no junto al .exe (carpeta de descargas).
        println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
        let mut r = winresource::WindowsResource::new();
        r.set_icon("assets/icon.ico").set("ProductName", "My Monitor").set("FileDescription", "My Monitor");
        r.compile().expect("recursos de Windows");
    }
}
