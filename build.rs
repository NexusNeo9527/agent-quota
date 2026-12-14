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

fn find_cat() -> Option<PathBuf> {
    let msys_cat = Path::new(r"C:\msys64\usr\bin\cat.exe");
    if msys_cat.is_file() {
        return Some(msys_cat.to_path_buf());
    }
    if let Ok(output) = Command::new("cat").arg("--version").output() {
        if output.status.success() {
            return Some(PathBuf::from("cat"));
        }
    }
    None
}

fn run_windres(windres: &Path, out_dir: &Path, preprocessor: Option<&Path>) -> Result<(), String> {
    let mut cmd = Command::new(windres);
    cmd.current_dir(out_dir);
    if let Some(pp) = preprocessor {
        cmd.arg(format!("--preprocessor={}", pp.display()))
            .arg("--preprocessor-arg=--");
    }
    cmd.args(["-O", "coff"]);
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
        cmd.args(["-F", "pe-x86-64"]);
    }
    cmd.args(["-i", "app.rc", "-o", "app_icon.o"]);

    let output = cmd.output().map_err(|e| e.to_string())?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

fn embed_app_icon(out_dir: &Path) {
    let Ok(manifest_dir) = env::var("CARGO_MANIFEST_DIR").map(PathBuf::from) else {
        return;
    };
    let icon_path = manifest_dir.join("assets").join("app-icon.ico");
    if !icon_path.is_file() {
        println!("cargo:warning=未找到应用图标 assets/app-icon.ico");
        return;
    }

    let Some(windres) = find_windres() else {
        println!("cargo:warning=未找到 windres，无法嵌入 Windows 应用图标");
        return;
    };

    // Copy icon into OUT_DIR so GNU windres reads a pure ASCII relative path.
    let copied_icon = out_dir.join("app-icon.ico");
    if let Err(err) = fs::copy(&icon_path, &copied_icon) {
        println!("cargo:warning=复制图标到构建目录失败: {err}");
        return;
    }

    let rc_path = out_dir.join("app.rc");
    let obj_path = out_dir.join("app_icon.o");
    if let Err(err) = fs::write(&rc_path, "1 ICON \"app-icon.ico\"\n") {
        println!("cargo:warning=写入 app.rc 失败: {err}");
        return;
    }

    let result = match find_cat() {
        Some(cat) => run_windres(&windres, out_dir, Some(&cat))
            .or_else(|_| run_windres(&windres, out_dir, None)),
        None => run_windres(&windres, out_dir, None),
    };

    match result {
        Ok(()) if obj_path.is_file() => {
            println!("cargo:rustc-link-arg-bin=agent-quota={}", obj_path.display());
        }
        Ok(()) => {
            println!("cargo:warning=windres 未生成 app_icon.o");
        }
        Err(err) => {
            println!("cargo:warning=windres 编译图标失败: {err}");
        }
    }
}
