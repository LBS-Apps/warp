use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use super::*;

fn install(config_dir: &Path, script: &str, mode: u32) -> PathBuf {
    let folder = config_dir.join("voice");
    fs::create_dir_all(&folder).unwrap();
    let program = folder.join("transcribe");
    fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(mode)).unwrap();
    program
}

fn transcribe(script: &str, wav: &[u8]) -> anyhow::Result<String> {
    let dir = tempfile::tempdir().unwrap();
    let transcriber = LocalTranscriber {
        program: install(dir.path(), script, 0o755),
    };
    let wav_base64 = base64::engine::general_purpose::STANDARD.encode(wav);
    warpui::r#async::block_on(transcriber.run(&wav_base64))
}

#[test]
fn finds_only_an_executable_program() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(find_program(dir.path()), None);

    install(dir.path(), "", 0o644);
    assert_eq!(find_program(dir.path()), None);

    let program = install(dir.path(), "", 0o755);
    assert_eq!(find_program(dir.path()), Some(program));
}

#[test]
fn hands_the_recording_over_and_returns_the_text() {
    let text = transcribe(r#"cat "$1""#, "תבדוק את ה-pull request".as_bytes()).unwrap();
    assert_eq!(text, "תבדוק את ה-pull request");
}

#[test]
fn text_is_always_one_line() {
    let text = transcribe(r"printf ' first\nsecond\r\n\nthird\n'", b"").unwrap();
    assert_eq!(text, "first second third");
}

#[test]
fn silence_gives_no_text() {
    assert_eq!(transcribe("exit 0", b"").unwrap(), "");
}

#[test]
fn a_failure_never_repeats_what_the_program_printed() {
    let error = transcribe("echo 'spoken words' | tee /dev/stderr; exit 3", b"").unwrap_err();
    let report = format!("{error:?}");
    assert!(report.contains('3'), "{report}");
    assert!(!report.contains("spoken words"), "{report}");
}

#[test]
fn the_recording_is_deleted_afterwards() {
    let path = transcribe(r#"echo "$1""#, b"audio").unwrap();
    assert!(path.contains("warp-voice-"), "{path}");
    assert!(!Path::new(&path).exists());
}
