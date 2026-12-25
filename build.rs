//! Ieliek ikonu Windows programmas failā.

fn main() {
    println!("cargo:rerun-if-changed=assets/logo/icon.ico");
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        let mut resource = winresource::WindowsResource::new();
        resource.set_icon("assets/logo/icon.ico").set("ProductName", "CUK-CUK MODBUS");
        resource.set("FileDescription", "CUK-CUK MODBUS");
        resource.compile().expect("could not add the icon to the program");
    }
}
