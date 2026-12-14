use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

fn main() {
    println!("cargo:rerun-if-changed=assets/app-icon.ico");
    println!("cargo:rerun-if-changed=build.rs");

    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };

    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        copy_mingw_libs(&out_dir);
    }

    embed_app_icon(&out_dir);
}

fn copy_mingw_libs(out_dir: &Path) {
    let mingw_lib = Path::new(r"C:\msys64\mingw64\lib");
    if !mingw_lib.is_dir() {
        return;
    }

    let mut copied_any = false;
    for lib in ["libshlwapi.a", "libopengl32.a"] {
        let src = mingw_lib.join(lib);
        if src.is_file() {
            let dst = out_dir.join(lib);
            if fs::copy(&src, &dst).is_ok() {
                copied_any = true;
            }
        }
    }

    if copied_any {
        println!("cargo:rustc-link-search=native={}", out_dir.display());
    }
}

fn find_windres() -> Option<PathBuf> {
    if let Ok(output) = Command::new("windres").arg("--version").output() {
        if output.status.success() {
            return Some(PathBuf::from("windres"));
        }
    }

    let mingw_windres = Path::new(r"C:\msys64\mingw64\bin\windres.exe");
    if mingw_windres.is_file() {
        return Some(mingw_windres.to_path_buf());
    }

    None
}

fn embed_app_icon(out_dir: &Path) {
    let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR").map(PathBuf::from) else {
        return;
    };
    let icon_path = manifest_dir.join("assets").join("app-icon.ico");
    if !icon_path.is_file() {
        return;
    }

    let Some(windres) = find_windres() else {
        return;
    };

    let rc_path = out_dir.join("app.rc");
    let obj_path = out_dir.join("app_icon.o");
    let normalized_icon = icon_path.to_string_lossy().replace('\\', "/");
    let rc_content = format!("1 ICON \"{normalized_icon}\"\n");

    if fs::write(&rc_path, rc_content).is_err() {
        return;
    }

    let status = Command::new(windres)
        .args(["-i"])
        .arg(&rc_path)
        .args(["-o"])
        .arg(&obj_path)
        .status();

    if let Ok(status) = status {
        if status.success() && obj_path.is_file() {
            println!("cargo:rustc-link-arg={}", obj_path.display());
        }
    }
}
