// Icono del .exe en Windows (assets/kyfa.ico, generado con packaging/make_icons.py).
fn main() {
    println!("cargo:rerun-if-changed=assets/kyfa.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/kyfa.ico");
        res.set("ProductName", "Kyfa");
        res.set("FileDescription", "Kyfa");
        if let Err(e) = res.compile() {
            // Sin el SDK de Windows (rc.exe) se compila igual, solo sin icono.
            println!("cargo:warning=no se pudo poner el icono al .exe: {e}");
        }
    }
}
