use std::{env, path::PathBuf, process::Command};

fn resource_compiler() -> PathBuf {
    if let Some(rc) = env::var_os("RC") {
        return rc.into();
    }
    // A Developer Command Prompt has the SDK on PATH. Regular shells often do not.
    let path = env::var_os("PATH").unwrap_or_default();
    if let Some(rc) = env::split_paths(&path)
        .map(|dir| dir.join("rc.exe"))
        .find(|p| p.is_file())
    {
        return rc;
    }
    let root = env::var_os("WindowsSdkDir")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("ProgramFiles(x86)").map(|p| PathBuf::from(p).join("Windows Kits/10"))
        })
        .expect("Set RC to the path of the Windows SDK resource compiler");
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    };
    std::fs::read_dir(root.join("bin"))
        .expect("Install the Windows SDK or set RC to the full path to rc.exe")
        .flatten()
        .map(|entry| entry.path().join(arch).join("rc.exe"))
        .filter(|path| path.is_file())
        .max()
        .expect("Could not find rc.exe in the Windows SDK")
}

fn main() {
    println!("cargo:rerun-if-changed=assets/QuickSnip.rc");
    println!("cargo:rerun-if-changed=assets/QuickSnip.ico");
    println!("cargo:rerun-if-env-changed=RC");
    println!("cargo:rerun-if-env-changed=WindowsSdkDir");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("QuickSnip.res");
    let status = Command::new(resource_compiler())
        .args(["/nologo", "/fo"])
        .arg(&out)
        .arg("assets/QuickSnip.rc")
        .status()
        .expect("Failed to start the Windows resource compiler");
    assert!(status.success(), "Unable to embed the QuickSnip icon");
    println!("cargo:rustc-link-arg={}", out.display());
}
