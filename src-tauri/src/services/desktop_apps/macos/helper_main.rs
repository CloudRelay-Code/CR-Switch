//! 此单用途 helper 仅在用户批准系统 /Applications 原位更新时运行。
#[cfg(target_os = "macos")]
fn main() {
    if let Err(reason) = cc_switch_lib::macos_bundle_commit_helper() {
        eprintln!("{reason}");
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("The macOS bundle commit helper requires macOS.");
    std::process::exit(1);
}
