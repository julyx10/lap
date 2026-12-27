/**
 * project: Lap
 * author:  julyx10
 * date:    2024-08-08
 */
use std::env;
use std::fmt::Write;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    write_build_info();
    build_libraw();

    // build tauri
    tauri_build::build();
}
/// writes the build information to a file
fn write_build_info() {
    let out_dir = env::var("OUT_DIR").unwrap();
    let dest_path = Path::new(&out_dir).join("build_info.rs");

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("Time went backwards");
    // This intentionally records the real build time for About/version
    // metadata, so Cargo will rewrite build_info.rs on each build.
    let timestamp = now.as_secs();
    let commit_hash = current_git_commit_hash().unwrap_or_default();

    let mut formatted = String::new();
    write!(
        &mut formatted,
        "pub const BUILD_UNIX_TIME: u64 = {};\npub const GIT_COMMIT_HASH: &str = {:?};",
        timestamp, commit_hash
    )
    .unwrap();

    fs::write(dest_path, formatted).unwrap();
}

fn current_git_commit_hash() -> Option<String> {
    println!("cargo:rerun-if-changed=../.git/HEAD");
    println!("cargo:rerun-if-changed=../.git/refs/heads");
    println!("cargo:rerun-if-changed=../.git/packed-refs");

    let output = Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }

    let hash = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (!hash.is_empty()).then_some(hash)
}

fn build_libraw() {
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let target_arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let is_windows = target_os == "windows";
    let is_linux_aarch64 = target_os == "linux" && target_arch == "aarch64";
    const LIBRAW_LINK_NAME: &str = "raw";
    const SHIM_LINK_NAME: &str = "lap_libraw_shim";

    println!("cargo:rerun-if-changed=src/libraw_shim.cpp");
    println!("cargo:rerun-if-changed=src/jpeg_shim.cpp");
    println!("cargo:rerun-if-changed=third_party/LibRaw");
    println!("cargo:rerun-if-changed=third_party/libjpeg-turbo");

    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out_dir = out_dir_path();

    // Build libjpeg-turbo from submodule
    let jpeg_build = build_libjpeg(&manifest_dir, &out_dir, is_windows);

    // Build LibRaw from submodule source using cc crate
    let libraw_source = manifest_dir.join("third_party/LibRaw");
    if !libraw_source.exists() {
        panic!(
            "LibRaw source not found at {}. Run: git submodule update --init --recursive",
            libraw_source.display()
        );
    }

    let libraw_sources = collect_cpp_sources(&libraw_source.join("src"));

    let mut build = cc::Build::new();
    build
        .cpp(true)
        .cargo_metadata(false)
        .include(&libraw_source)
        .warnings(false)
        .define("LIBRAW_BUILDLIB", None);

    if is_windows {
        build
            .flag("/std:c++17")
            .flag("/EHsc")
            .define("WIN32", None)
            .define("LIBRAW_NODLL", None);
    } else {
        build
            .flag_if_supported("-std=c++17")
            .flag_if_supported("-w");
    }
    if is_linux_aarch64 {
        // Avoid GCC's AArch64 outline atomics helpers
        // (__aarch64_swp8_sync / __aarch64_ldadd8_sync), which are not
        // resolved by libatomic on the GitHub Actions ARM runner.
        build.flag_if_supported("-mno-outline-atomics");
    }

    if let Some(jpeg) = &jpeg_build {
        for inc in &jpeg.include_dirs {
            build.include(inc);
        }
        build.define("USE_JPEG", None);
    }

    for source_file in &libraw_sources {
        build.file(source_file);
    }

    build.compile(LIBRAW_LINK_NAME);

    // Build the shim (must compile before emitting -ljpeg so the linker
    // processes libjpeg after liblap_libraw_shim, which references jpeg).
    let mut shim = cc::Build::new();
    shim.cpp(true)
        .cargo_metadata(false)
        .include(&libraw_source)
        .include(libraw_source.join("libraw"))
        .warnings(false)
        .file("src/libraw_shim.cpp")
        .file("src/jpeg_shim.cpp");

    if let Some(jpeg) = &jpeg_build {
        for inc in &jpeg.include_dirs {
            shim.include(inc);
        }
        let jpeg_src_dir = manifest_dir.join("third_party/libjpeg-turbo/src");
        if jpeg_src_dir.exists() {
            shim.include(&jpeg_src_dir);
        }
    }

    if is_windows {
        shim.flag("/std:c++17")
            .flag("/EHsc")
            .define("WIN32", None)
            .define("LIBRAW_NODLL", None);
    } else {
        shim.flag_if_supported("-std=c++17");
    }
    if is_linux_aarch64 {
        shim.flag_if_supported("-mno-outline-atomics");
    }

    shim.compile(SHIM_LINK_NAME);

    let mut has_transupp = false;
    if let Some(jpeg) = &jpeg_build {
        let transupp_c = manifest_dir.join("third_party/libjpeg-turbo/src/transupp.c");
        if transupp_c.exists() {
            let mut transupp = cc::Build::new();
            transupp
                .cargo_metadata(false)
                .warnings(false)
                .file(&transupp_c)
                .include(manifest_dir.join("third_party/libjpeg-turbo/src"));
            for inc in &jpeg.include_dirs {
                transupp.include(inc);
            }
            if is_linux_aarch64 {
                transupp.flag_if_supported("-mno-outline-atomics");
            }
            transupp.compile("lap_jpeg_transupp");
            has_transupp = true;
        }
    }

    // cc::Build is compiled with cargo_metadata(false), so emit the search
    // path and link directives explicitly to preserve linker ordering.
    println!("cargo:rustc-link-search=native={}", out_dir.display());
    if let Some(jpeg) = &jpeg_build {
        println!("cargo:rustc-link-search=native={}", jpeg.lib_dir.display());
    }

    // On Linux with static linking, libraw, libjpeg, and the shim are
    // interdependent. Use --start-group / --end-group via raw linker args to
    // let the linker resolve symbols across the archives iteratively, and to
    // bypass Cargo's deduplication of rustc-link-lib directives.
    if target_os == "linux" {
        println!("cargo:rustc-link-arg=-Wl,--start-group");
        println!("cargo:rustc-link-arg=-l{}", LIBRAW_LINK_NAME);
        if let Some(jpeg) = &jpeg_build {
            println!("cargo:rustc-link-arg=-l{}", jpeg.lib_name);
        }
        println!("cargo:rustc-link-arg=-l{}", SHIM_LINK_NAME);
        if has_transupp {
            println!("cargo:rustc-link-arg=-llap_jpeg_transupp");
        }
        println!("cargo:rustc-link-arg=-Wl,--end-group");
    } else {
        println!("cargo:rustc-link-lib=static={}", LIBRAW_LINK_NAME);
        println!("cargo:rustc-link-lib=static={}", SHIM_LINK_NAME);
        if has_transupp {
            println!("cargo:rustc-link-lib=static=lap_jpeg_transupp");
        }
        if let Some(jpeg) = &jpeg_build {
            println!("cargo:rustc-link-lib=static={}", jpeg.lib_name);
        }
    }

    if is_windows {
        println!("cargo:rustc-link-lib=ws2_32");
    } else {
        println!("cargo:rustc-link-lib=z");
        println!("cargo:rustc-link-lib=m");
        match target_os.as_str() {
            "macos" => println!("cargo:rustc-link-lib=c++"),
            "linux" => println!("cargo:rustc-link-lib=stdc++"),
            _ => {}
        }
    }

    // Native clipboard shims for formats that must be published together.
    if target_os == "macos" {
        println!("cargo:rerun-if-changed=src/pasteboard.mm");
        cc::Build::new()
            .file("src/pasteboard.mm")
            .compile("lap_pasteboard");
        println!("cargo:rustc-link-lib=framework=AppKit");
    } else if target_os == "linux" {
        println!("cargo:rerun-if-changed=src/clipboard_linux.c");
        let gtk = pkg_config::Config::new()
            .probe("gtk+-3.0")
            .expect("gtk+-3.0 is required to build the Linux clipboard shim");
        let mut build = cc::Build::new();
        build.file("src/clipboard_linux.c");
        for include_path in gtk.include_paths {
            build.include(include_path);
        }
        build.compile("lap_clipboard");
    }
}

struct JpegBuild {
    include_dirs: Vec<PathBuf>,
    lib_dir: PathBuf,
    lib_name: String,
}

fn build_libjpeg(manifest_dir: &Path, out_dir: &Path, is_windows: bool) -> Option<JpegBuild> {
    let source_dir = manifest_dir.join("third_party/libjpeg-turbo");
    if !source_dir.exists() {
        println!(
            "cargo:warning=libjpeg-turbo submodule not found at {}. Run: git submodule update --init --recursive",
            source_dir.display()
        );
        return None;
    }

    let build_root = out_dir.join("libjpeg-build");
    let binary_dir = build_root.join("build");

    let (static_lib, lib_name) = if is_windows {
        ("jpeg-static.lib", "jpeg-static")
    } else {
        ("libjpeg.a", "jpeg")
    };
    let static_lib_path = binary_dir.join(static_lib);
    let static_lib_path_release = binary_dir.join("Release").join(static_lib);

    fs::create_dir_all(&binary_dir).unwrap();

    if !static_lib_path.exists() && !static_lib_path_release.exists() {
        let mut configure = Command::new("cmake");
        if !is_windows {
            configure.arg("-G").arg("Unix Makefiles");
        }
        configure
            .arg("-DCMAKE_BUILD_TYPE=Release")
            .arg("-DCMAKE_POSITION_INDEPENDENT_CODE=ON")
            .arg("-DENABLE_SHARED=FALSE")
            .arg("-DENABLE_STATIC=TRUE")
            .arg(source_dir.as_os_str())
            .current_dir(&binary_dir);

        run_command(&mut configure, "configure libjpeg-turbo");

        let jobs = env::var("NUM_JOBS").unwrap_or_else(|_| "1".to_string());
        run_command(
            Command::new("cmake")
                .arg("--build")
                .arg(".")
                .arg("--target")
                .arg("jpeg-static")
                .arg("--config")
                .arg("Release")
                .arg("--parallel")
                .arg(jobs)
                .current_dir(&binary_dir),
            "build libjpeg-turbo",
        );
    }

    let final_lib_dir = if static_lib_path_release.exists() {
        binary_dir.join("Release")
    } else {
        binary_dir.clone()
    };

    Some(JpegBuild {
        include_dirs: vec![binary_dir, source_dir.join("src")],
        lib_dir: final_lib_dir,
        lib_name: lib_name.to_string(),
    })
}

/// Recursively collect all .cpp files under a directory
fn collect_cpp_sources(dir: &Path) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources.extend(collect_cpp_sources(&path));
            } else if path.extension().is_some_and(|ext| ext == "cpp") {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                if !name.ends_with("_ph.cpp") {
                    sources.push(path);
                }
            }
        }
    }
    sources.sort();
    sources
}

fn out_dir_path() -> PathBuf {
    PathBuf::from(env::var("OUT_DIR").unwrap())
}

fn run_command(command: &mut Command, description: &str) {
    let status = command
        .status()
        .unwrap_or_else(|e| panic!("Failed to {description}: {e}"));
    if !status.success() {
        panic!("Failed to {description}: exit status {status}");
    }
}
