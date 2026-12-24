//! Programs this app starts, and that must not outlive it, even if it is killed.
use std::ffi::{OsStr, OsString};
use std::process::Command;

/// The program in a group of its own, so that it can be ended together with all it starts (system::Group).
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let mut command = Command::new(program);
        // SAFETY: a single call that is safe between fork and exec.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        command.process_group(0);
        command
    }
    // Elsewhere the system does not do that, so this app itself stands between, see with_me().
    #[cfg(not(target_os = "linux"))]
    {
        let mut command = Command::new(std::env::var_os("APP").map_or_else(|| std::env::current_exe().unwrap_or_default(), Into::into)); // APP: in a module
        command.arg("--with-me").arg(program);
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        #[cfg(windows)]
        command.env(FOR, std::process::id().to_string());
        command
    }
}

/// Runs a program and gives back its end. If whoever started this is gone, so is the program with all it started.
#[cfg(unix)]
pub fn with_me(program: &OsStr, args: &[OsString]) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    // SAFETY: only asks for a number.
    let parent = || unsafe { libc::getppid() };
    let first = parent();
    let mut child = match Command::new(program).args(args).spawn() {
        Ok(child) => child,
        Err(err) => {
            eprintln!("{}: {err}", program.display());
            return 127;
        }
    };
    std::thread::spawn(move || loop {
        if parent() != first {
            // SAFETY: only sends a signal; the group is this program's own, see command().
            unsafe { libc::kill(0, libc::SIGKILL) };
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    });
    child.wait().map_or(1, |end| end.code().unwrap_or(128 + end.signal().unwrap_or(0)))
}

/// Who asked for it. Windows does not tell a program who started it.
#[cfg(windows)]
const FOR: &str = "MIRROR_NIKKI_FOR";

/// The same on Windows: a job that ends all in it once this program is gone, however that happens.
#[cfg(windows)]
pub fn with_me(program: &OsStr, args: &[OsString]) -> i32 {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::Threading::*;
    let owner: u32 = std::env::var(FOR).ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    // SAFETY: the calls get values of this function's own. The job is meant to stay open as long as this program lives.
    let bound = unsafe {
        let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
        let mut rules: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        rules.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        !job.is_null()
            && SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const rules).cast(), size_of_val(&rules) as u32) != 0
            && AssignProcessToJobObject(job, GetCurrentProcess()) != 0
    };
    if !bound {
        eprintln!("{}: it cannot be bound to the app: {}", program.display(), std::io::Error::last_os_error());
        return 126;
    }
    std::thread::spawn(move || {
        // SAFETY: only waits for the end of the one that asked; if it is gone already there is nothing to open.
        unsafe {
            let asked = OpenProcess(PROCESS_SYNCHRONIZE, 0, owner);
            if asked.is_null() || WaitForSingleObject(asked, INFINITE) == WAIT_OBJECT_0 {
                std::process::exit(1);
            }
        }
    });
    let mut child = match Command::new(program).args(args).env_remove(FOR).creation_flags(CREATE_NO_WINDOW).spawn() {
        Ok(child) => child,
        Err(err) => {
            eprintln!("{}: {err}", program.display());
            return 127;
        }
    };
    child.wait().map_or(1, |end| end.code().unwrap_or(1))
}
