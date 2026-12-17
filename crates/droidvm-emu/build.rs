//! Windows GNU 下 unicorn 静态库自带 winpthreads，与 std 的 pthread 重复定义。
fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows")
        && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu")
    {
        println!("cargo:rustc-link-arg=-Wl,--allow-multiple-definition");
    }
}
