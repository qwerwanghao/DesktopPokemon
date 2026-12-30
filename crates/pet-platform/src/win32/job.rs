//! Bind the Job at CreateProcessW time. Assigning a running child afterwards
//! lets it spawn an uncontained descendant before the assignment.
use crate::{sandbox::prepare, PlatformError, SandboxedProcessOutput, SandboxedProcessSpec};
use std::{
    ffi::{OsStr, OsString},
    io::{self, Read},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    process::Command,
    time::Duration,
};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Foundation::*,
        System::{JobObjects::*, SystemInformation::GetSystemDirectoryW, Threading::*},
    },
};

fn raw(h: &impl AsRawHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}

struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.0) }
    }
}

fn wide(value: &OsStr) -> Result<Vec<u16>, PlatformError> {
    let mut out: Vec<_> = value.encode_wide().collect();
    if out.contains(&0) {
        return Err(PlatformError::OsFailure("embedded NUL".into()));
    }
    out.push(0);
    Ok(out)
}

// MS C runtime argv quoting. No shell or batch execution.
fn command_line(cmd: &Command) -> Result<Vec<u16>, PlatformError> {
    let mut line = vec![];
    for arg in std::iter::once(cmd.get_program()).chain(cmd.get_args()) {
        if !line.is_empty() {
            line.push(32);
        }
        line.push(34);
        let mut slashes = 0;
        for ch in arg.encode_wide() {
            match ch {
                0 => return Err(PlatformError::OsFailure("embedded NUL".into())),
                92 => slashes += 1,
                _ => {
                    let count = if ch == 34 { slashes * 2 + 1 } else { slashes };
                    line.extend(std::iter::repeat_n(92, count));
                    line.push(ch);
                    slashes = 0;
                }
            }
        }
        line.extend(std::iter::repeat_n(92, slashes * 2));
        line.push(34);
    }
    line.push(0);
    Ok(line)
}

pub(crate) struct Child {
    job: OwnedHandle,
    process: OwnedHandle,
    pid: u32,
    _dir: Option<tempfile::TempDir>,
}
impl Child {
    pub(crate) fn spawn(
        spec: &SandboxedProcessSpec,
        input: &impl AsRawHandle,
        output: &impl AsRawHandle,
        error: &impl AsRawHandle,
    ) -> Result<Self, PlatformError> {
        let (cmd, dir) = prepare(spec)?;
        if !spec
            .program
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
        {
            return Err(PlatformError::Unsupported("expected .exe"));
        }
        let program = wide(cmd.get_program())?;
        let cwd = wide(cmd.get_current_dir().expect("sandbox").as_os_str())?;
        let mut line = command_line(&cmd)?;
        let mut environment = Vec::new();
        let mut vars: Vec<_> = cmd.get_envs().collect();
        vars.sort_by_key(|(key, _)| key.to_ascii_uppercase());
        for (key, value) in vars {
            if let Some(value) = value {
                environment.extend(key.encode_wide());
                environment.push(61);
                environment.extend(wide(value)?);
            }
        }
        environment.extend([0, 0]);
        let handles = [raw(input), raw(output), raw(error)];
        // All attribute values and the aligned backing buffer outlive CreateProcessW.
        // Only these three standard handles are inheritable, never the Job itself.
        unsafe {
            let job = OwnedHandle::from_raw_handle(CreateJobObjectW(None, None)?.0);
            let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(
                raw(&job),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            )?;
            let jobs = [raw(&job)];
            let mut bytes = 0;
            let _ = InitializeProcThreadAttributeList(None, 2, None, &mut bytes);
            if bytes == 0 {
                return Err(windows::core::Error::from_thread().into());
            }
            let mut buffer = vec![0usize; bytes.div_ceil(size_of::<usize>())];
            let list = LPPROC_THREAD_ATTRIBUTE_LIST(buffer.as_mut_ptr().cast());
            InitializeProcThreadAttributeList(Some(list), 2, None, &mut bytes)?;
            let _guard = Attributes(list);
            for h in handles {
                SetHandleInformation(h, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT)?;
            }
            for (id, values) in [
                (PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs[..]),
                (PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles[..]),
            ] {
                UpdateProcThreadAttribute(
                    list,
                    0,
                    id as usize,
                    Some(values.as_ptr().cast()),
                    size_of_val(values),
                    None,
                    None,
                )?;
            }
            let startup = STARTUPINFOEXW {
                StartupInfo: STARTUPINFOW {
                    cb: size_of::<STARTUPINFOEXW>() as u32,
                    dwFlags: STARTF_USESTDHANDLES,
                    hStdInput: handles[0],
                    hStdOutput: handles[1],
                    hStdError: handles[2],
                    ..Default::default()
                },
                lpAttributeList: list,
            };
            let mut info = PROCESS_INFORMATION::default();
            CreateProcessW(
                PCWSTR(program.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
                Some(environment.as_ptr().cast()),
                PCWSTR(cwd.as_ptr()),
                &startup.StartupInfo,
                &mut info,
            )?;
            drop(OwnedHandle::from_raw_handle(info.hThread.0));
            Ok(Self {
                job,
                process: OwnedHandle::from_raw_handle(info.hProcess.0),
                pid: info.dwProcessId,
                _dir: dir,
            })
        }
    }
    fn exited(&self, wait_ms: u32) -> Result<bool, PlatformError> {
        match unsafe { WaitForSingleObject(raw(&self.process), wait_ms) } {
            WAIT_OBJECT_0 => Ok(true),
            WAIT_TIMEOUT => Ok(false),
            _ => Err(windows::core::Error::from_thread().into()),
        }
    }
    pub(crate) async fn wait(&self) -> Result<Option<i32>, PlatformError> {
        while !self.exited(0)? {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut code = 0;
        unsafe {
            GetExitCodeProcess(raw(&self.process), &mut code)?;
        }
        Ok(Some(code as i32))
    }
}

async fn read(
    pipe: io::PipeReader,
    cap: usize,
    name: &'static str,
) -> Result<Vec<u8>, PlatformError> {
    tokio::task::spawn_blocking(move || {
        let mut bytes = vec![];
        pipe.take(cap as u64 + 1).read_to_end(&mut bytes)?;
        if bytes.len() > cap {
            return Err(PlatformError::OsFailure(format!("{name} limit exceeded")));
        }
        Ok(bytes)
    })
    .await
    .map_err(|e| PlatformError::OsFailure(e.to_string()))?
}

pub(crate) async fn execute(
    spec: &SandboxedProcessSpec,
) -> Result<SandboxedProcessOutput, PlatformError> {
    let (out, err, child, mut stdin) = {
        let (out, writer) = io::pipe()?;
        let (err, errors) = io::pipe()?;
        let (input, stdin) = io::pipe()?;
        (
            out,
            err,
            Child::spawn(spec, &input, &writer, &errors)?,
            stdin,
        )
    };
    // Dropping this future closes the Job, releasing both blocking readers.
    let data = spec.stdin.clone().unwrap_or_default();
    let ((), stdout, stderr, exit_code) = tokio::try_join!(
        async move {
            use std::io::Write;
            tokio::task::spawn_blocking(move || stdin.write_all(&data))
                .await
                .map_err(|_| PlatformError::Unsupported("stdin writer"))??;
            Ok(())
        },
        read(out, spec.stdout_limit, "stdout"),
        read(err, spec.stderr_limit, "stderr"),
        child.wait()
    )?;
    Ok(SandboxedProcessOutput {
        exit_code,
        stdout,
        stderr,
    })
}

pub struct JobProbe(Child);
impl JobProbe {
    pub fn launch() -> Result<Self, PlatformError> {
        let mut path = [0u16; 260];
        let n = unsafe { GetSystemDirectoryW(Some(&mut path)) } as usize;
        if n == 0 || n >= path.len() {
            return Err(PlatformError::OsFailure(
                "system directory unavailable".into(),
            ));
        }
        let ping = PathBuf::from(OsString::from_wide(&path[..n])).join("ping.exe");
        let spec = SandboxedProcessSpec::new(ping, vec!["-t".into(), "127.0.0.1".into()]);
        let stdout = std::fs::File::create("NUL")?;
        let stderr = stdout.try_clone()?;
        let child = Child::spawn(&spec, &std::fs::File::open("NUL")?, &stdout, &stderr)?;
        if child.exited(100)? {
            return Err(PlatformError::OsFailure("probe exited at launch".into()));
        }
        Ok(Self(child))
    }
    pub fn pid(&self) -> u32 {
        self.0.pid
    }
    pub fn stop(self) -> Result<(), PlatformError> {
        unsafe {
            TerminateJobObject(raw(&self.0.job), 1)?;
        }
        if !self.0.exited(2000)? {
            return Err(PlatformError::OsFailure("probe still active".into()));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[tokio::test]
    async fn captures_output_of_a_job_member() {
        let spec = super::SandboxedProcessSpec::new(
            std::env::current_exe().unwrap(),
            vec!["--list".into()],
        );
        let out = super::execute(&spec).await.unwrap();
        assert_eq!(out.exit_code, Some(0));
        assert!(String::from_utf8_lossy(&out.stdout).contains("captures_output_of_a_job_member"));
    }

    #[test]
    fn closing_job_terminates_probe() {
        let probe = super::JobProbe::launch().unwrap();
        let process = probe.0.process.try_clone().unwrap();
        drop(probe);
        assert_eq!(
            unsafe { super::WaitForSingleObject(super::raw(&process), 2000) },
            super::WAIT_OBJECT_0
        );
    }
}
