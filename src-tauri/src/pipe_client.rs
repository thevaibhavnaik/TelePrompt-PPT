use anyhow::{Context, Result};
use std::sync::Mutex;
use teleprompt_ipc::{default_pipe_name, IpcCommand, IpcResponse};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, GetLastError, ERROR_PIPE_BUSY, INVALID_HANDLE_VALUE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_GENERIC_READ, FILE_GENERIC_WRITE, FILE_SHARE_NONE,
    OPEN_EXISTING,
};
use windows::Win32::System::Pipes::WaitNamedPipeW;

static PIPE_LOCK: Mutex<()> = Mutex::new(());

pub fn send_pipe_command(cmd: &IpcCommand) -> Result<IpcResponse> {
    let _guard = PIPE_LOCK.lock().map_err(|_| anyhow::anyhow!("Pipe mutex poisoned"))?;
    let pipe_name = default_pipe_name();
    let wide: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();

    unsafe {
        let mut handle = INVALID_HANDLE_VALUE;
        for attempt in 0..5 {
            match CreateFileW(
                PCWSTR(wide.as_ptr()),
                (FILE_GENERIC_READ | FILE_GENERIC_WRITE).0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                Default::default(),
                None,
            ) {
                Ok(h) if h != INVALID_HANDLE_VALUE => {
                    handle = h;
                    break;
                }
                _ => {
                    let err = GetLastError();
                    if err == ERROR_PIPE_BUSY && attempt < 4 {
                        let _ = WaitNamedPipeW(PCWSTR(wide.as_ptr()), 1000);
                        continue;
                    }
                    if attempt < 2 {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        continue;
                    }
                    anyhow::bail!("Presentation engine pipe is not available ({:?})", err);
                }
            }
        }

        if handle == INVALID_HANDLE_VALUE {
            anyhow::bail!("Presentation engine pipe is not available");
        }

        let mut payload = serde_json::to_vec(cmd)?;
        payload.push(b'\n');

        let mut written = 0u32;
        let write_res = WriteFile(handle, Some(&payload), Some(&mut written), None);
        if let Err(e) = write_res {
            let _ = CloseHandle(handle);
            anyhow::bail!("Failed to write IPC command: {}", e);
        }

        let mut resp_buf = Vec::new();
        let mut chunk = [0u8; 4096];
        loop {
            let mut read = 0u32;
            let read_res = ReadFile(handle, Some(&mut chunk), Some(&mut read), None);
            if read_res.is_err() || read == 0 {
                break;
            }
            resp_buf.extend_from_slice(&chunk[..read as usize]);
            if resp_buf.contains(&b'\n') {
                break;
            }
        }
        let _ = CloseHandle(handle);

        let line = String::from_utf8_lossy(&resp_buf);
        let trimmed = line.trim();
        let resp: IpcResponse =
            serde_json::from_str(trimmed).context("Failed to parse engine IPC response")?;
        Ok(resp)
    }
}
