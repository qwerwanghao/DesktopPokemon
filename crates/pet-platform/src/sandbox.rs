use crate::PlatformError;
use std::{path::PathBuf, process::Command, time::Duration};
use tokio_util::sync::CancellationToken;

/// The caller must authorize the executable and its inference-only flags.
/// Process containment is not a filesystem or network sandbox.
#[derive(Debug)]
pub struct SandboxedProcessSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub timeout: Duration,
    pub stdout_limit: usize,
    pub stderr_limit: usize,
}

impl SandboxedProcessSpec {
    pub fn new(program: impl Into<PathBuf>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            timeout: Duration::from_secs(60),
            stdout_limit: 256 * 1024,
            stderr_limit: 64 * 1024,
        }
    }
}

#[derive(Debug)]
pub struct SandboxedProcessOutput {
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

pub(crate) fn prepare(
    spec: &SandboxedProcessSpec,
) -> Result<(Command, tempfile::TempDir), PlatformError> {
    if !spec.program.is_absolute()
        || spec.timeout.is_zero()
        || spec.timeout > Duration::from_secs(60)
        || spec.stdout_limit > 256 * 1024
        || spec.stderr_limit > 64 * 1024
    {
        return Err(PlatformError::OsFailure(
            "invalid executable or sandbox limits".into(),
        ));
    }
    #[cfg(windows)]
    let dir = {
        let root = PathBuf::from(
            std::env::var_os("LOCALAPPDATA").ok_or(PlatformError::Unsupported("LOCALAPPDATA"))?,
        )
        .join(r"DesktopPokemonPet\sandbox\cli-empty");
        std::fs::create_dir_all(&root)?;
        tempfile::tempdir_in(root)?
    };
    #[cfg(not(windows))]
    let dir = tempfile::tempdir()?;
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args).current_dir(dir.path()).env_clear();
    for key in [
        "PATH",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "TEMP",
        "TMP",
        "SystemRoot",
        "PATHEXT",
    ] {
        if let Some(value) = std::env::var_os(key) {
            cmd.env(key, value);
        }
    }
    Ok((cmd, dir))
}

pub(crate) async fn run(
    spec: SandboxedProcessSpec,
    cancel: CancellationToken,
) -> Result<SandboxedProcessOutput, PlatformError> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Err(PlatformError::OsFailure("cancelled".into())),
        _ = tokio::time::sleep(spec.timeout) => Err(PlatformError::OsFailure("timeout".into())),
        result = execute(&spec) => result,
    }
}

#[cfg(windows)]
use crate::win32::job::execute;

#[cfg(unix)]
async fn execute(spec: &SandboxedProcessSpec) -> Result<SandboxedProcessOutput, PlatformError> {
    use std::{os::unix::process::CommandExt, process::Stdio};
    use tokio::io::{AsyncRead, AsyncReadExt};

    struct Group(i32);
    impl Drop for Group {
        fn drop(&mut self) {
            // The child is the leader of its own process group. Never signal our group.
            unsafe {
                libc::killpg(self.0, libc::SIGKILL);
            }
        }
    }
    async fn read(
        pipe: impl AsyncRead + Unpin,
        cap: usize,
        name: &str,
    ) -> Result<Vec<u8>, PlatformError> {
        let mut bytes = Vec::new();
        pipe.take(cap as u64 + 1).read_to_end(&mut bytes).await?;
        if bytes.len() > cap {
            return Err(PlatformError::OsFailure(format!("{name} limit exceeded")));
        }
        Ok(bytes)
    }

    let (mut cmd, _dir) = prepare(spec)?;
    cmd.process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()?;
    let _group = Group(child.id().expect("new child") as i32);
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let (stdout, stderr, exit_code) = tokio::try_join!(
        read(stdout, spec.stdout_limit, "stdout"),
        read(stderr, spec.stderr_limit, "stderr"),
        async { Ok(child.wait().await?.code()) }
    )?;
    Ok(SandboxedProcessOutput {
        exit_code,
        stdout,
        stderr,
    })
}

#[cfg(not(any(unix, windows)))]
async fn execute(_: &SandboxedProcessSpec) -> Result<SandboxedProcessOutput, PlatformError> {
    Err(PlatformError::Unsupported("process containment"))
}
