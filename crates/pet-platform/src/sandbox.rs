use crate::PlatformError;
use std::{path::PathBuf, process::Command, time::Duration};
use tokio_util::sync::CancellationToken;

/// The caller must authorize the executable and its inference-only flags.
/// Process containment is not a filesystem or network sandbox.
pub struct SandboxedProcessSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub stdin: Option<Vec<u8>>,
    pub env_allowlist: Option<Vec<String>>,
    pub working_dir: Option<PathBuf>,
    pub timeout: Duration,
    pub stdout_limit: usize,
    pub stderr_limit: usize,
}

// Keep Debug usable by callers without exposing prompts in argv or stdin.
impl std::fmt::Debug for SandboxedProcessSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxedProcessSpec")
            .field("timeout", &self.timeout)
            .field("stdout_limit", &self.stdout_limit)
            .field("stderr_limit", &self.stderr_limit)
            .finish_non_exhaustive()
    }
}

impl SandboxedProcessSpec {
    pub fn new(program: impl Into<PathBuf>, args: Vec<String>) -> Self {
        Self {
            program: program.into(),
            args,
            stdin: None,
            env_allowlist: None,
            working_dir: None,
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

pub const SAFE_ENV: [&str; 8] = [
    "PATH",
    "USERPROFILE",
    "APPDATA",
    "LOCALAPPDATA",
    "TEMP",
    "TMP",
    "SystemRoot",
    "PATHEXT",
];

#[cfg(windows)]
fn sandbox_root() -> Result<PathBuf, PlatformError> {
    let root = PathBuf::from(
        std::env::var_os("LOCALAPPDATA").ok_or(PlatformError::Unsupported("LOCALAPPDATA"))?,
    )
    .join(r"DesktopPokemonPet\sandbox\cli-empty");
    std::fs::create_dir_all(&root)?;
    Ok(root)
}

pub fn sandbox_dir() -> Result<tempfile::TempDir, PlatformError> {
    #[cfg(windows)]
    return Ok(tempfile::tempdir_in(sandbox_root()?)?);
    #[cfg(not(windows))]
    Ok(tempfile::tempdir()?)
}

pub(crate) fn prepare(
    spec: &SandboxedProcessSpec,
) -> Result<(Command, Option<tempfile::TempDir>), PlatformError> {
    if !spec.program.is_absolute()
        || spec.stdin.as_ref().is_some_and(|v| v.len() > 1024 * 1024)
        || spec.timeout.is_zero()
        || spec.timeout > Duration::from_secs(60)
        || spec.stdout_limit > 256 * 1024
        || spec.stderr_limit > 64 * 1024
    {
        return Err(PlatformError::OsFailure(
            "invalid executable or sandbox limits".into(),
        ));
    }
    let mut cmd = Command::new(&spec.program);
    let dir = if let Some(path) = &spec.working_dir {
        if !path.is_absolute() || path.is_symlink() || path.read_dir()?.next().is_some() {
            return Err(PlatformError::Unsupported("expected empty sandbox"));
        }
        #[cfg(windows)]
        if !path
            .canonicalize()?
            .starts_with(sandbox_root()?.canonicalize()?)
        {
            return Err(PlatformError::Unsupported("outside CLI sandbox"));
        }
        cmd.current_dir(path);
        None
    } else {
        let tmp = sandbox_dir()?;
        cmd.current_dir(tmp.path());
        Some(tmp)
    };
    cmd.args(&spec.args).env_clear();
    if spec.env_allowlist.as_ref().is_some_and(|keys| {
        keys.iter()
            .any(|key| !SAFE_ENV.iter().any(|k| k.eq_ignore_ascii_case(key)))
    }) {
        return Err(PlatformError::Unsupported("unsafe environment"));
    }
    for key in SAFE_ENV {
        if spec
            .env_allowlist
            .as_ref()
            .is_none_or(|keys| keys.iter().any(|k| k.eq_ignore_ascii_case(key)))
        {
            cmd.envs(std::env::var_os(key).map(|v| (key, v)));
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
        .stdin(if spec.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = tokio::process::Command::from(cmd)
        .kill_on_drop(true)
        .spawn()?;
    let _group = Group(child.id().expect("new child") as i32);
    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let input = child.stdin.take();
    let ((), stdout, stderr, exit_code) = tokio::try_join!(
        async {
            use tokio::io::AsyncWriteExt;
            if let Some(mut pipe) = input {
                pipe.write_all(spec.stdin.as_deref().unwrap_or_default())
                    .await?;
            }
            Ok(())
        },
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

#[cfg(unix)]
struct Group(i32);
#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        // The child is the leader of its own process group. Never signal our group.
        unsafe {
            libc::killpg(self.0, libc::SIGKILL);
        }
    }
}

/// Line-oriented, single-owner session. Cancellation of a partial frame is
/// terminal: drop the session rather than resuming an ambiguous transaction.
pub struct SandboxedStdio {
    #[cfg(unix)]
    _group: Group,
    #[cfg(unix)]
    child: tokio::process::Child,
    #[cfg(windows)]
    child: crate::win32::job::Child,
    #[cfg(unix)]
    _dir: Option<tempfile::TempDir>,
    input: Option<std::io::PipeWriter>,
    output: Option<std::io::BufReader<std::io::PipeReader>>,
}

impl SandboxedStdio {
    pub(crate) fn spawn(spec: SandboxedProcessSpec) -> Result<Self, PlatformError> {
        if spec.stdin.is_some() {
            return Err(PlatformError::Unsupported("interactive session owns stdin"));
        }
        let (stdin, input) = std::io::pipe()?;
        let (output, stdout) = std::io::pipe()?;
        #[cfg(unix)]
        let (child, dir) = {
            use std::os::unix::process::CommandExt;
            let (mut cmd, dir) = prepare(&spec)?;
            cmd.process_group(0)
                .stdin(stdin)
                .stdout(stdout)
                .stderr(std::process::Stdio::null());
            (
                tokio::process::Command::from(cmd)
                    .kill_on_drop(true)
                    .spawn()?,
                dir,
            )
        };
        #[cfg(windows)]
        let child = crate::win32::job::Child::spawn(
            &spec,
            &stdin,
            &stdout,
            &std::fs::File::create("NUL")?,
        )?;
        #[cfg(any(unix, windows))]
        return Ok(Self {
            #[cfg(unix)]
            _group: Group(child.id().expect("new child") as i32),
            child,
            #[cfg(unix)]
            _dir: dir,
            input: Some(input),
            output: Some(std::io::BufReader::new(output)),
        });
        #[cfg(not(any(unix, windows)))]
        Err(PlatformError::Unsupported("process containment"))
    }

    pub async fn write_line(&mut self, mut data: Vec<u8>) -> Result<(), PlatformError> {
        use std::io::Write;
        if data.len() > 1024 * 1024 || data.contains(&b'\n') {
            return Err(PlatformError::Unsupported("invalid frame"));
        }
        data.push(b'\n');
        let mut pipe = self
            .input
            .take()
            .ok_or(PlatformError::Unsupported("stdin closed"))?;
        self.input = Some(
            tokio::task::spawn_blocking(move || {
                pipe.write_all(&data)?;
                Ok::<_, std::io::Error>(pipe)
            })
            .await
            .map_err(|_| PlatformError::Unsupported("stdin writer"))??,
        );
        Ok(())
    }

    /// Returns up to cap+1 bytes so the consumer can distinguish truncation.
    pub async fn read_line(&mut self, cap: usize) -> Result<Vec<u8>, PlatformError> {
        use std::io::{BufRead, Read};
        let mut pipe = self
            .output
            .take()
            .ok_or(PlatformError::Unsupported("stdout closed"))?;
        let (pipe, data) = tokio::task::spawn_blocking(move || {
            let mut data = Vec::new();
            pipe.by_ref()
                .take(cap.min(1024 * 1024) as u64 + 1)
                .read_until(b'\n', &mut data)?;
            Ok::<_, std::io::Error>((pipe, data))
        })
        .await
        .map_err(|_| PlatformError::Unsupported("stdout reader"))??;
        self.output = Some(pipe);
        Ok(data)
    }

    pub async fn shutdown(mut self) -> Result<(), PlatformError> {
        drop(self.input.take());
        #[cfg(any(unix, windows))]
        if let Ok(result) =
            tokio::time::timeout(Duration::from_millis(500), self.child.wait()).await
        {
            result?;
        }
        // Closing the job / dropping Group also reaps any remaining descendants.
        Ok(())
    }
}
