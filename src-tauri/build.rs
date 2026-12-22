fn main() {
    // BiRefNet, for Remove background (src/background.rs), runs where ONNX
    // Runtime does: Windows, Macs with Apple silicon and Linux on x86_64 and
    // ARM
    println!("cargo::rustc-check-cfg=cfg(birefnet)");
    let os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let arch = std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    if os == "windows" || (os == "macos" && arch == "aarch64") || (os == "linux" && matches!(arch.as_str(), "x86_64" | "aarch64")) {
        println!("cargo:rustc-cfg=birefnet");
    }
    // ONNX Runtime, linked in on Windows, links to DirectML, which isn't on
    // every Windows. It's loaded only once Upscale uses the graphics card,
    // after checking it's there (src/upscale.rs), so Ligma starts without it
    if os == "windows" && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg=/DELAYLOAD:DirectML.dll");
        println!("cargo:rustc-link-lib=delayimp");
        copy_msvc_runtime(&arch);
    }
    // Which DXC's linked in, as what it's compiled is only good for the same
    // one (src/native_renderer/dxc_cache.rs)
    if os == "windows" {
        let lock = std::fs::read_to_string("Cargo.lock").unwrap_or_default();
        let version = lock.replace('\r', "").split_once("name = \"mach-dxcompiler-rs\"\nversion = \"").and_then(|(_, rest)| Some(rest.split_once('"')?.0.to_string()));
        println!("cargo:rustc-env=LIGMA_DXC={}", version.expect("mach-dxcompiler-rs in Cargo.lock"));
        println!("cargo:rerun-if-changed=Cargo.lock");
    }
    // The commit built, for dev traces
    if let Ok(out) = std::process::Command::new("git").args(["rev-parse", "--short", "HEAD"]).output() {
        if out.status.success() {
            println!("cargo:rustc-env=LIGMA_COMMIT={}", String::from_utf8_lossy(&out.stdout).trim());
            // Built again once the commit changes: HEAD's log moves with each
            if let Ok(log) = std::process::Command::new("git").args(["rev-parse", "--git-path", "logs/HEAD"]).output() {
                println!("cargo:rerun-if-changed={}", String::from_utf8_lossy(&log.stdout).trim());
            }
        }
    }
    if os == "linux" {
        copy_electron();
    }
    tauri_build::build()
}

// Ligma's windows on Linux are Electron's (src/electron.rs), the version
// package.json pins, which npm installs. It's copied here and installed with
// Ligma's resources (tauri.linux.conf.json). Its default app stays: that's
// what loads the app Ligma starts it with
fn copy_electron() {
    use std::path::{Path, PathBuf};
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    // Or another Electron of the same version, for packagers building
    // without npm
    println!("cargo:rerun-if-env-changed=LIGMA_ELECTRON_DIST");
    let src = std::env::var_os("LIGMA_ELECTRON_DIST")
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.join("../node_modules/electron/dist"));
    let dest = manifest.join("gen/electron");
    println!("cargo:rerun-if-changed={}", src.join("version").display());
    let version = |dir: &Path| std::fs::read_to_string(dir.join("version")).ok();
    let Some(wanted) = version(&src) else {
        panic!("Electron not found in {}, run npm install", src.display())
    };
    if version(&dest).as_ref() == Some(&wanted) {
        return;
    }
    let _ = std::fs::remove_dir_all(&dest);
    copy_dir(&src, &dest).unwrap_or_else(|e| panic!("copying Electron: {e}"));
}

fn copy_dir(src: &std::path::Path, dest: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dest)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let to = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &to)?;
        } else {
            std::fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

// ONNX Runtime's C++ needs the MSVC C++ runtime DLLs, which a fresh Windows
// doesn't have. They're copied here from Visual Studio's redist folder and
// installed next to ligma.exe (tauri.windows.conf.json), as Microsoft allows
const MSVC_RUNTIME: [&str; 4] = [
    "msvcp140.dll",
    "msvcp140_1.dll",
    "vcruntime140.dll",
    "vcruntime140_1.dll",
];

fn copy_msvc_runtime(arch: &str) {
    use std::path::PathBuf;
    let dest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("gen/msvc-runtime");
    for dll in MSVC_RUNTIME {
        println!("cargo:rerun-if-changed={}", dest.join(dll).display());
    }
    let arch = match arch {
        "x86_64" => "x64",
        "aarch64" => "arm64",
        "x86" => "x86",
        other => panic!("no MSVC runtime for {other}"),
    };
    let src = find_msvc_redist(arch).unwrap_or_else(|| {
        panic!("MSVC runtime for {arch} not found, install Visual Studio's C++ build tools")
    });
    std::fs::create_dir_all(&dest).unwrap();
    for dll in MSVC_RUNTIME {
        let from = src.join(dll);
        std::fs::copy(&from, dest.join(dll))
            .unwrap_or_else(|e| panic!("copying {}: {e}", from.display()));
    }
}

// The newest <redist>\MSVC\<version>\<arch>\Microsoft.VC*.CRT, from the
// Developer Command Prompt's VCToolsRedistDir or else vswhere
fn find_msvc_redist(arch: &str) -> Option<std::path::PathBuf> {
    use std::path::{Path, PathBuf};
    let crt_in = |version: &Path| -> Option<PathBuf> {
        std::fs::read_dir(version.join(arch)).ok()?.flatten().map(|e| e.path()).find(|p| {
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            name.starts_with("Microsoft.VC") && name.ends_with(".CRT") && p.join("msvcp140_1.dll").is_file()
        })
    };
    println!("cargo:rerun-if-env-changed=VCToolsRedistDir");
    if let Some(dir) = std::env::var_os("VCToolsRedistDir") {
        if let Some(crt) = crt_in(Path::new(&dir)) {
            return Some(crt);
        }
    }
    let vswhere = PathBuf::from(std::env::var_os("ProgramFiles(x86)")?)
        .join("Microsoft Visual Studio/Installer/vswhere.exe");
    let out = std::process::Command::new(vswhere)
        .args(["-latest", "-products", "*", "-property", "installationPath"])
        .output()
        .ok()?;
    let install = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let mut versions: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(Path::new(&install).join("VC/Redist/MSVC"))
        .ok()?
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let parts: Option<Vec<u32>> = name.split('.').map(|n| n.parse().ok()).collect();
            Some((parts?, e.path()))
        })
        .collect();
    versions.sort();
    versions.iter().rev().find_map(|(_, path)| crt_in(path))
}
