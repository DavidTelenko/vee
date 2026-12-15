fn main() {
    println!(
        "cargo::rustc-env=VEE_BUILD_TARGET={}",
        std::env::var("TARGET").expect("TARGET set by cargo")
    );
    println!(
        "cargo::rustc-env=VEE_BUILD_HOST={}",
        std::env::var("HOST").expect("HOST set by cargo")
    );
}
