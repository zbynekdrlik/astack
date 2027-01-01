//! Cargo names the library of a package from git otherwise than that of one from
//! a path, and applications take this crate by a tag.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The test of an application that has an older build in its folders, too.
const TEST: &str = r#"
#[test]
fn the_plug_in_is_found() {
    let program = std::env::current_exe().expect("it runs");
    let name = |hash: &str| {
        let (prefix, suffix) = (std::env::consts::DLL_PREFIX, std::env::consts::DLL_SUFFIX);
        format!("{prefix}astack_testplug-{hash}{suffix}")
    };
    let other = program.with_file_name(name("0123456789abcdef"));
    std::fs::write(&other, "of another build").expect("a file");
    let folder = program.with_file_name("plug-ins");
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir(&folder).expect("a folder");
    let plugin = astack_testplug::install(&folder).expect("it was built");
    let library = plugin.join("Contents/x86_64-linux/astack-testplug.so");
    let library = if cfg!(windows) { plugin } else { library };
    assert!(std::fs::metadata(library).expect("a file").len() > 10_000);
}
"#;

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("a folder");
    for entry in fs::read_dir(from).expect("a folder") {
        let entry = entry.expect("an entry");
        let to = to.join(entry.file_name());
        if entry.path().is_dir() {
            copy(&entry.path(), &to);
        } else {
            fs::copy(entry.path(), &to).expect("there is room");
        }
    }
}

fn run(command: &mut Command) {
    let output = command.output().expect("it starts");
    let said = String::from_utf8_lossy(&output.stderr);
    let printed = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "{command:?}\n{said}\n{printed}");
}

#[test]
fn an_application_that_takes_it_by_git_finds_the_plug_in() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let root = crates.join("../..");
    let place = tempfile::tempdir().expect("a folder");

    // This crate alone in a repository, as it is now, committed or not.
    let repository = place.path().join("astack");
    copy(&crates, &repository.join("crates/astack-testplug"));
    let manifest = fs::read_to_string(root.join("Cargo.toml")).expect("the workspace");
    fs::write(repository.join("Cargo.toml"), manifest).expect("there is room");
    let git = |arguments: &[&str]| {
        let mut git = Command::new("git");
        let own = ["-c", "user.name=test", "-c", "user.email=test@localhost"];
        run(git.current_dir(&repository).args(own).args(arguments));
    };
    git(&["init", "--quiet"]);
    git(&["add", "."]);
    git(&["commit", "--quiet", "--no-gpg-sign", "-m", "test"]);

    let application = place.path().join("application");
    fs::create_dir_all(application.join("tests")).expect("a folder");
    fs::create_dir_all(application.join("src")).expect("a folder");
    let address = repository.display().to_string().replace('\\', "/");
    let slash = if address.starts_with('/') { "" } else { "/" };
    let manifest = format!(
        "[package]\nname = \"application\"\nversion = \"1.0.0\"\nedition = \"2024\"\n\n\
         [dev-dependencies]\nastack-testplug = {{ git = \"file://{slash}{address}\" }}\n"
    );
    fs::write(application.join("Cargo.toml"), manifest).expect("there is room");
    fs::write(application.join("src/lib.rs"), "").expect("there is room");
    fs::write(application.join("tests/found.rs"), TEST).expect("there is room");
    // The same versions as here, which are on this computer already.
    fs::copy(root.join("Cargo.lock"), application.join("Cargo.lock")).expect("there is room");
    // A newer cargo gives everything it builds a folder of its own; the one of
    // this repository does so when it is asked to.
    for (target, asked) in [("target", None), ("apart", Some("-Zbuild-dir-new-layout"))] {
        let mut cargo = Command::new(env!("CARGO"));
        cargo
            .current_dir(&application)
            .env_remove("CARGO_TARGET_DIR")
            .env("RUSTC_BOOTSTRAP", "1")
            .args(["test", "--target-dir", target])
            .args(asked);
        run(&mut cargo);
    }
    let apart = application.join("apart/debug/build/astack-testplug");
    assert!(apart.is_dir(), "it was not built as a newer cargo does");
}
