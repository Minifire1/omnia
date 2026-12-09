//! Installs the real global logger, so it lives in its own test binary.

use omnia_kernel::{DataDir, Redactor, init_logging, register_secret};

#[test]
fn writes_redacted_lines_to_a_file_in_the_data_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = DataDir::at(tmp.path());
    dir.ensure().unwrap();

    let redactor = Redactor::default();
    redactor.register_secret("planted-secret-4f1c");
    let guard = init_logging(&dir.logs_dir(), redactor).unwrap();
    tracing::info!(detail = "planted-secret-4f1c", "starting with key sk-ant-0123456789abcdefXYZ");
    // A secret registered later, through the installed logger, is removed too.
    register_secret("late-secret-9d2e");
    tracing::info!("the key late-secret-9d2e was loaded");
    drop(guard); // flushes the background writer

    let files: Vec<_> = std::fs::read_dir(dir.logs_dir()).unwrap().map(|e| e.unwrap().path()).collect();
    assert_eq!(files.len(), 1, "expected one log file, found {files:?}");
    let name = files[0].file_name().unwrap().to_string_lossy().into_owned();
    assert!(name.starts_with("omnia") && name.ends_with(".log"), "{name}");

    let content = std::fs::read_to_string(&files[0]).unwrap();
    assert!(content.contains("starting with key"), "{content}");
    assert!(!content.contains("planted-secret-4f1c"), "{content}");
    assert!(!content.contains("0123456789abcdef"), "{content}");
    assert!(content.contains("was loaded") && !content.contains("late-secret-9d2e"), "{content}");

    assert!(init_logging(&dir.logs_dir(), Redactor::default()).is_err(), "second install must fail");
}
