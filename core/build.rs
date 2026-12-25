// The web UI is embedded into the binary; it has to be built first.
fn main() {
    for f in ["index.html", "app.js", "style.css"] {
        let p = std::path::Path::new("../web/dist").join(f);
        if !p.exists() {
            panic!("web/dist/{f} is missing: run `npm install && npm run build` in web/ first");
        }
        println!("cargo:rerun-if-changed={}", p.display());
    }
}
