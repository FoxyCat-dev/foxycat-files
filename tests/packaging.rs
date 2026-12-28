//! Packaging and dependency contract tests (`SPEC-FILES-001` NFR-FILES-001).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MANIFEST_DIR: &str = env!("CARGO_MANIFEST_DIR");

fn repo_path(relative: &str) -> PathBuf {
    Path::new(MANIFEST_DIR).join(relative)
}

/// REQ: NFR-FILES-001 — no Qt/GTK dependency, shared crates pinned to exact
/// `foxycat-common` revisions, bundled fallback icons present, Makefile wires
/// the release binary.
#[test]
fn dependency_audit_and_install_target() {
    let manifest = fs::read_to_string(repo_path("Cargo.toml")).unwrap();
    let mut pinned = 0;
    let mut in_dependencies = false;
    for raw in manifest.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_dependencies = line == "[dependencies]";
            continue;
        }
        if !in_dependencies || line.is_empty() || line.starts_with('#') {
            continue;
        }
        let dep = line
            .split('=')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        assert!(
            !dep.contains("gtk") && !dep.contains("qt"),
            "forbidden GUI dependency: {dep}"
        );
        if dep.starts_with("foxycat-") {
            pinned += 1;
            assert!(
                line.contains("git = \"https://github.com/FoxyCat-dev/foxycat-common\"")
                    && line.contains("rev = \""),
                "must pin shared crate: {line}"
            );
            assert!(
                !line.contains("branch =") && !line.contains("tag ="),
                "must not float: {line}"
            );
            let rev = line
                .split("rev = \"")
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .unwrap_or("");
            assert_eq!(rev.len(), 40);
            assert!(rev.chars().all(|c| c.is_ascii_hexdigit()));
        }
    }
    assert_eq!(pinned, 3);
    for icon in [
        "assets/folder.png",
        "assets/file.png",
        "assets/symlink.png",
        "assets/trash.png",
        "assets/nav-back.png",
        "assets/nav-forward.png",
        "assets/nav-up.png",
        "assets/toolbar-search.png",
        "assets/toolbar-grid.png",
        "assets/toolbar-list.png",
        "assets/toolbar-sort.png",
    ] {
        assert!(repo_path(icon).is_file(), "missing bundled icon {icon}");
    }
    let makefile = fs::read_to_string(repo_path("Makefile")).unwrap();
    assert!(
        makefile.contains("target/release/foxycat-files")
            && makefile.contains("$(BINDIR)/foxycat-files")
    );
    let has_make = Command::new("make")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok();
    if has_make {
        let temp = tempfile::tempdir().unwrap();
        let dry = Command::new("make")
            .args(["-n", "install-binary"])
            .arg(format!("DESTDIR={}", temp.path().display()))
            .arg("PREFIX=/usr")
            .current_dir(MANIFEST_DIR)
            .output()
            .unwrap();
        assert!(dry.status.success());
        let out = String::from_utf8_lossy(&dry.stdout);
        assert!(
            out.contains("target/release/foxycat-files")
                && out.contains(&format!("{}/usr/bin/foxycat-files", temp.path().display()))
        );
    }
}
