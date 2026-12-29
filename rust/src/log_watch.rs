//! Directory changes are wakeups only. GameLog's byte cursor determines
//! which records to deliver, including when Windows coalesces notifications.
use std::{io, os::windows::ffi::OsStrExt, path::Path};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    },
    System::Threading::WaitForSingleObject,
};

pub struct LogWatch(HANDLE);

impl LogWatch {
    pub fn open(path: &Path) -> Option<Self> {
        let path = std::path::absolute(path).ok()?;
        let folder: Vec<_> = path
            .parent()?
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let flags =
            FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
        // SAFETY: the UTF-16 path is terminated and valid throughout the call.
        let handle = unsafe { FindFirstChangeNotificationW(folder.as_ptr(), 0, flags) };
        (handle != INVALID_HANDLE_VALUE).then(|| Self(handle))
    }

    pub fn wait(&self, timeout_ms: u32) -> io::Result<()> {
        // SAFETY: this thread exclusively owns the notification handle.
        // Re-arm before inspecting the file so concurrent appends wake us again.
        unsafe {
            match WaitForSingleObject(self.0, timeout_ms) {
                WAIT_TIMEOUT => Ok(()),
                WAIT_OBJECT_0 if FindNextChangeNotification(self.0) != 0 => Ok(()),
                _ => Err(io::Error::last_os_error()),
            }
        }
    }
}

impl Drop for LogWatch {
    fn drop(&mut self) {
        // SAFETY: this handle came from FindFirstChangeNotificationW.
        unsafe {
            FindCloseChangeNotification(self.0);
        }
    }
}
