use std::fs;
use std::process::Command;

#[test]
fn checks_need_a_repository_suite() {
    let root = tempfile::tempdir().unwrap();
    let config = root.path().join(".github/ankiquest-ci.yml");
    fs::create_dir(config.parent().unwrap()).unwrap();

    let run = || {
        Command::new(env!("CARGO_BIN_EXE_ankiquest-ci"))
            .arg("checks")
            .current_dir(root.path())
            .output()
            .unwrap()
    };
    for contents in [None, Some("checks: []\nscripts: []\n")] {
        if let Some(contents) = contents {
            fs::write(&config, contents).unwrap();
        }
        let output = run();
        assert!(!output.status.success());
        assert!(String::from_utf8_lossy(&output.stderr).contains(".github/ankiquest-ci.yml"));
    }

    fs::write(root.path().join("notice"), "ready").unwrap();
    fs::write(config, "checks: [{name: notice, files: [notice], contains: [ready]}]").unwrap();
    assert!(run().status.success());
}
