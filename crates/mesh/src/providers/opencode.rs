use super::{Provider, ProviderError};
use crate::prompt;
use crate::protocol::{GenerateRequest, GenerateResponse, Locality, ProviderInfo};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const AGENT_FILE: &str = "---\ndescription: Answers Aetherion operator questions using supplied evidence and local procedures only\nmode: primary\nhidden: true\npermissions:\n  - action: \"*\"\n    resource: \"*\"\n    effect: deny\n---\n\nYou are an inference-only assistant embedded in Aetherion. Do not use tools,\nread or write files, run commands, browse the web, or delegate to other agents.\nUse only the evidence and procedures explicitly included in the user message.\nClearly separate observed facts from interpretation, cite procedure titles when\nprovided, and abstain when the provided context does not support a conclusion.\nDo not claim that a recommendation was executed.\n";

const TIMEOUT: Duration = Duration::from_secs(180);

/// Inference through the OpenCode CLI using a tools-denied agent. OpenCode
/// forwards to whatever model the user configured, which is normally a cloud
/// model, so this provider is reported as `Locality::Cloud`.
pub struct OpenCodeProvider {
    program: PathBuf,
    workdir: PathBuf,
    model: Option<String>,
}

impl OpenCodeProvider {
    /// Finds the OpenCode CLI (env override, PATH, or the OpenChamber bundle).
    pub fn discover(workdir: &Path) -> Option<Self> {
        let program = std::env::var_os("AETHERION_OPENCODE_BIN")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| {
                std::env::var_os("PATH").and_then(|paths| {
                    std::env::split_paths(&paths)
                        .map(|dir| dir.join("opencode"))
                        .find(|p| p.is_file())
                })
            })
            .or_else(|| {
                let bundled = PathBuf::from("/Applications/OpenChamber.app/Contents/Resources/opencode-cli/opencode");
                bundled.is_file().then_some(bundled)
            })?;
        Some(Self {
            program,
            workdir: workdir.to_path_buf(),
            model: std::env::var("AETHERION_OPENCODE_MODEL").ok(),
        })
    }

    fn ensure_agent(&self) -> std::io::Result<()> {
        let dir = self.workdir.join(".opencode").join("agents");
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("aetherion-inference.md");
        if std::fs::read_to_string(&file).ok().as_deref() != Some(AGENT_FILE) {
            std::fs::write(file, AGENT_FILE)?;
        }
        Ok(())
    }
}

impl Provider for OpenCodeProvider {
    fn id(&self) -> &str {
        "opencode"
    }

    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: "opencode".into(),
            kind: "opencode".into(),
            label: "OpenCode (cloud-backed model)".into(),
            models: vec![self.model.clone().unwrap_or_else(|| "opencode default".into())],
            locality: Locality::Cloud,
            tier: 3,
            ready: self.program.is_file(),
            detail: if self.program.is_file() {
                format!("CLI at {}", self.program.display())
            } else {
                "OpenCode CLI not found".into()
            },
            max_context_tokens: None,
            constraints: vec!["data leaves this device".into()],
            features: vec![],
        }
    }

    fn generate(&self, req: &GenerateRequest) -> Result<GenerateResponse, ProviderError> {
        self.ensure_agent().map_err(|e| ProviderError::Failed(format!("prepare agent: {e}")))?;
        let started = Instant::now();
        let mut command = Command::new(&self.program);
        command
            .arg("run")
            .args(["--format", "json", "--agent", "aetherion-inference", "--archived"])
            .args(["--title", "Aetherion inference"]);
        if let Some(model) = &self.model {
            command.args(["--model", model]);
        }
        command
            .arg(prompt::single_message(req, None))
            .current_dir(&self.workdir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = command
            .spawn()
            .map_err(|e| ProviderError::Unavailable(format!("launch OpenCode: {e}")))?;
        let mut stdout = child.stdout.take().expect("piped stdout");
        let mut stderr = child.stderr.take().expect("piped stderr");
        let out_reader = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stdout.read_to_string(&mut text);
            text
        });
        let err_reader = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        });

        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() > TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(ProviderError::Failed("OpenCode timed out".into()));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(80)),
                Err(e) => return Err(ProviderError::Failed(e.to_string())),
            }
        };
        let stdout_text = out_reader.join().unwrap_or_default();
        let stderr_text = err_reader.join().unwrap_or_default();

        let mut texts = Vec::new();
        let mut error = None;
        for line in stdout_text.lines() {
            let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            match value["type"].as_str() {
                Some("text") => {
                    if let Some(t) = value.pointer("/part/text").and_then(|t| t.as_str()) {
                        texts.push(t.to_string());
                    }
                }
                Some("error") => {
                    error = value
                        .pointer("/error/message")
                        .and_then(|m| m.as_str())
                        .map(str::to_string);
                }
                _ => {}
            }
        }
        if let Some(message) = error {
            return Err(ProviderError::Failed(message));
        }
        if !status.success() && texts.is_empty() {
            let detail = stderr_text.trim();
            return Err(ProviderError::Failed(if detail.is_empty() {
                format!("OpenCode exited with {status}")
            } else {
                detail.to_string()
            }));
        }
        let text = texts.join("").trim().to_string();
        if text.is_empty() {
            return Err(ProviderError::Failed("OpenCode returned no text".into()));
        }
        Ok(GenerateResponse {
            text,
            provider_id: "opencode".into(),
            model: self.model.clone().unwrap_or_else(|| "opencode default".into()),
            latency_ms: started.elapsed().as_millis() as u64,
        })
    }
}
