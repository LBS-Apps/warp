//! Speech to text by a program on this machine instead of Warp's server.
//!
//! The program is `voice/transcribe` in Warp's config folder: it gets the path of a WAV file
//! (16 kHz, mono, 16 bit) as its only argument and prints the text. When it exists, the microphone
//! button of the CLI agent toolbar works without Warp AI, an account or a voice quota, and no
//! recording leaves the machine. `script/local-voice/transcribe` is one such program.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use anyhow::{Context as _, anyhow};
use async_trait::async_trait;
use base64::Engine as _;
use command::r#async::Command;
use warp_util::path::file_exists_and_is_executable;
use warpui::r#async::FutureExt as _;

use super::transcriber::Transcriber;
use crate::server::server_api::TranscribeError;
use crate::server::team_scope::RequestTeamScope;

/// A safety net against a program that hangs; ten minutes of speech take about one minute.
const TIMEOUT: Duration = Duration::from_secs(180);

static PROGRAM: LazyLock<Option<PathBuf>> =
    LazyLock::new(|| find_program(&warp_core::paths::data_dir()));

/// Whether this machine transcribes by itself. Looked up once: a program added while Warp runs is
/// picked up at the next start.
#[cfg(feature = "voice_input")]
pub fn is_available() -> bool {
    PROGRAM.is_some()
}

fn find_program(config_dir: &Path) -> Option<PathBuf> {
    let program = config_dir.join("voice").join("transcribe");
    file_exists_and_is_executable(&program).then_some(program)
}

pub struct LocalTranscriber {
    program: PathBuf,
}

impl LocalTranscriber {
    pub fn new() -> Option<Self> {
        PROGRAM.clone().map(|program| Self { program })
    }

    async fn run(&self, wav_base64: &str) -> anyhow::Result<String> {
        let wav = base64::engine::general_purpose::STANDARD
            .decode(wav_base64)
            .context("Recording is not valid base64")?;
        // Deleted when it goes out of scope, whatever the outcome.
        let mut recording = tempfile::Builder::new()
            .prefix("warp-voice-")
            .suffix(".wav")
            .tempfile()
            .context("Failed to create a file for the recording")?;
        recording
            .write_all(&wav)
            .context("Failed to save the recording")?;

        let mut command = Command::new(&self.program);
        command.arg(recording.path()).kill_on_drop(true);
        let output = command
            .output()
            .with_timeout(TIMEOUT)
            .await
            .map_err(|_| anyhow!("Local transcription timed out"))?
            .context("Failed to start local transcription")?;
        if !output.status.success() {
            // What the program printed may hold spoken words or file paths, and this error can end
            // up in a crash report, so it only carries the status.
            return Err(anyhow!("Local transcription failed ({})", output.status));
        }
        // One line: a line break typed into a CLI agent could submit the prompt.
        let text = String::from_utf8_lossy(&output.stdout);
        Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

#[async_trait]
impl Transcriber for LocalTranscriber {
    async fn transcribe(
        &self,
        wav_base64: String,
        _language: Option<String>,
        _team_scope: RequestTeamScope,
    ) -> Result<String, TranscribeError> {
        self.run(&wav_base64).await.map_err(TranscribeError::Other)
    }
}

#[cfg(all(test, unix))]
#[path = "local_tests.rs"]
mod tests;
