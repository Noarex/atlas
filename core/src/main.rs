fn main() {
    std::process::exit(atlas_core::cli::run(std::env::args().skip(1).collect()));
}
