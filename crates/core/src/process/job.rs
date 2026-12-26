use std::process::Child;

use crate::error::Result;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::os::windows::io::AsRawHandle;
    use std::ptr;

    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    use crate::error::WebCrateError;

    /// RAII wrapper around a Windows Job Object configured with
    /// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, guaranteeing zero orphaned child processes
    /// even if the daemon crashes or is forcefully terminated.
    pub struct JobObject {
        handle: HANDLE,
    }

    // Safety: Windows Job Object handles are kernel objects safe to send/share across threads.
    unsafe impl Send for JobObject {}
    unsafe impl Sync for JobObject {}

    impl JobObject {
        pub fn new() -> Result<Self> {
            let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
            if handle.is_null() {
                let code = unsafe { GetLastError() };
                return Err(WebCrateError::WindowsApi {
                    context: "CreateJobObjectW".to_string(),
                    code,
                });
            }

            let job = Self { handle };

            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;

            let ok = unsafe {
                SetInformationJobObject(
                    job.handle,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as *const _,
                    std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            };
            if ok == 0 {
                let code = unsafe { GetLastError() };
                return Err(WebCrateError::WindowsApi {
                    context: "SetInformationJobObject".to_string(),
                    code,
                });
            }

            Ok(job)
        }

        pub fn assign_child(&self, child: &Child) -> Result<()> {
            let proc_handle = child.as_raw_handle() as HANDLE;
            let ok = unsafe { AssignProcessToJobObject(self.handle, proc_handle) };
            if ok == 0 {
                let code = unsafe { GetLastError() };
                return Err(WebCrateError::WindowsApi {
                    context: "AssignProcessToJobObject".to_string(),
                    code,
                });
            }
            Ok(())
        }

        pub fn terminate(&self, exit_code: u32) -> Result<()> {
            let ok = unsafe { TerminateJobObject(self.handle, exit_code) };
            if ok == 0 {
                let code = unsafe { GetLastError() };
                return Err(WebCrateError::WindowsApi {
                    context: "TerminateJobObject".to_string(),
                    code,
                });
            }
            Ok(())
        }
    }

    impl Drop for JobObject {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    CloseHandle(self.handle);
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;

    pub struct JobObject;

    impl JobObject {
        pub fn new() -> Result<Self> {
            Ok(Self)
        }

        pub fn assign_child(&self, _child: &Child) -> Result<()> {
            Ok(())
        }

        pub fn terminate(&self, _exit_code: u32) -> Result<()> {
            Ok(())
        }
    }
}

pub use imp::JobObject;
