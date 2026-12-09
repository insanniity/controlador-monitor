use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn find_webview2_dll(build_dir: &Path, arch: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(build_dir).ok()?;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if name_str.starts_with("webview2-com-sys") {
            let direct = entry.path().join("out").join(arch).join("WebView2Loader.dll");
            if direct.is_file() {
                return Some(direct);
            }
            // Cargo >= 1.85 / newer layout may nest hash directories under webview2-com-sys/<hash>/out/<arch>
            if let Ok(sub_entries) = fs::read_dir(entry.path()) {
                for sub in sub_entries.flatten() {
                    let nested = sub.path().join("out").join(arch).join("WebView2Loader.dll");
                    if nested.is_file() {
                        return Some(nested);
                    }
                }
            }
        }
    }
    None
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("x86_64") => "x64",
        Ok("aarch64") => "arm64",
        Ok("x86") => "x86",
        _ => "x64",
    };

    let Ok(out_dir) = env::var("OUT_DIR") else {
        return;
    };
    let out_path = PathBuf::from(out_dir);

    // Walk up from OUT_DIR until we reach the profile directory (e.g. target/release or target/debug)
    let mut profile_dir = None;
    for ancestor in out_path.ancestors() {
        if ancestor.file_name().and_then(|n| n.to_str()) == Some("build") {
            profile_dir = ancestor.parent().map(Path::to_path_buf);
            break;
        }
    }

    if let Some(profile_dir) = profile_dir {
        let build_dir = profile_dir.join("build");
        if let Some(dll_src) = find_webview2_dll(&build_dir, arch) {
            let dll_dst = profile_dir.join("WebView2Loader.dll");
            let _ = fs::copy(&dll_src, &dll_dst);
        }
    }
}
