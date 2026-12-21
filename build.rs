//! Embeds the application icon into the GUI executable's Windows resources.
//!
//! The resource compiler is not part of the Rust toolchain, so it is located
//! from `PDXNEXT_RC`, `PATH`, a Visual Studio installation (via vswhere) or
//! the Windows SDK. When none is available the build still succeeds; only the
//! PE icon is missing.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/assets/pdxnext.ico");
    println!("cargo:rerun-if-env-changed=PDXNEXT_RC");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        // GPUI builder chains in unoptimized debug builds can consume most of
        // Windows' default 1 MB main-thread stack. Reserve 8 MB (matching
        // typical Linux/macOS defaults) so debug sessions never overflow.
        println!("cargo:rustc-link-arg-bin=pdxnext-rust=/STACK:8388608");
    }
    let Some(compiler) = find_resource_compiler() else {
        println!(
            "cargo:warning=no resource compiler (rc.exe, llvm-rc or windres) found; \
             the executable will not embed the app icon"
        );
        return;
    };

    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("manifest dir"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("out dir"));
    let icon = manifest.join("src").join("assets").join("pdxnext.ico");
    if !icon.is_file() {
        println!(
            "cargo:warning=missing {}; run tools/generate-icon.ps1",
            icon.display()
        );
        return;
    }
    let rc_file = out.join("pdxnext.rc");
    let resource = out.join("pdxnext.res");
    let icon_literal = icon.to_string_lossy().replace('\\', "/");
    std::fs::write(&rc_file, format!("1 ICON \"{icon_literal}\"\n")).expect("write rc file");

    let is_windres = compiler
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.to_ascii_lowercase().contains("windres"));
    let mut command = Command::new(&compiler);
    if is_windres {
        command.arg("-O").arg("res").arg("-o").arg(&resource);
    } else {
        command.arg("/fo").arg(&resource).arg("/nologo");
    }
    command.arg(&rc_file);
    let status = command
        .status()
        .unwrap_or_else(|error| panic!("failed to run {}: {error}", compiler.display()));
    if !status.success() {
        panic!("{} failed with {status}", compiler.display());
    }
    println!("cargo:rustc-link-arg-bin=pdxnext-rust={}", resource.display());
}

fn find_resource_compiler() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("PDXNEXT_RC") {
        let path = PathBuf::from(explicit);
        if path.is_file() {
            return Some(path);
        }
    }
    for name in ["rc.exe", "llvm-rc.exe", "windres.exe"] {
        if let Some(found) = search_path(name) {
            return Some(found);
        }
    }
    for root in visual_studio_roots() {
        for relative in [
            "VC/Tools/Llvm/x64/bin/llvm-rc.exe",
            "VC/Tools/Llvm/bin/llvm-rc.exe",
        ] {
            let candidate = root.join(relative);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    for root in windows_sdk_roots() {
        if let Ok(versions) = std::fs::read_dir(&root) {
            let mut versions: Vec<PathBuf> = versions.flatten().map(|entry| entry.path()).collect();
            versions.sort();
            versions.reverse();
            for version in versions {
                for arch in ["x64", "x86"] {
                    let candidate = version.join("bin").join(arch).join("rc.exe");
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
    }
    None
}

fn search_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn visual_studio_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let base = std::env::var_os("ProgramFiles(x86)")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .map(PathBuf::from);
    let Some(base) = base else {
        return roots;
    };
    let vswhere = base
        .join("Microsoft Visual Studio")
        .join("Installer")
        .join("vswhere.exe");
    if vswhere.is_file() {
        if let Ok(output) = Command::new(vswhere)
            .args(["-latest", "-products", "*", "-property", "installationPath"])
            .output()
        {
            if output.status.success() {
                let text = String::from_utf8_lossy(&output.stdout).trim().to_string();
                if !text.is_empty() {
                    roots.push(PathBuf::from(text));
                }
            }
        }
    }
    if let Some(install) = std::env::var_os("VSINSTALLDIR") {
        roots.push(PathBuf::from(install));
    }
    roots
}

fn windows_sdk_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(base) = std::env::var_os("ProgramFiles(x86)") {
        roots.push(Path::new(&base).join("Windows Kits").join("10").join("bin"));
    }
    if let Some(sdk) = std::env::var_os("WindowsSdkDir") {
        roots.push(PathBuf::from(sdk).join("bin"));
    }
    roots
}
