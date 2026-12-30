use anyhow::Result;
use std::mem::size_of;
use std::ptr::null_mut;
use teleprompt_ipc::{default_pipe_name, validate_command, IpcCommand, IpcResponse};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{
    CloseHandle, GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE, HLOCAL, INVALID_HANDLE_VALUE,
};
use windows::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows::Win32::Storage::FileSystem::{
    FlushFileBuffers, ReadFile, WriteFile, PIPE_ACCESS_DUPLEX,
};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE, PIPE_TYPE_BYTE,
    PIPE_WAIT,
};

pub fn run_pipe_server<F>(mut handler: F) -> Result<()>
where
    F: FnMut(IpcCommand) -> (IpcResponse, bool),
{
    let pipe_name = default_pipe_name();
    let wide_name: Vec<u16> = pipe_name.encode_utf16().chain(std::iter::once(0)).collect();

    // Keep the pipe handle alive across client connections so the pipe name never disappears
    let mut handle = create_restricted_pipe(&wide_name)?;

    loop {
        let connected = unsafe { ConnectNamedPipe(handle, None) };
        let is_ok = match connected {
            Ok(()) => true,
            Err(e) => (unsafe { GetLastError() == ERROR_PIPE_CONNECTED }) || e.code().is_ok(),
        };

        if is_ok {
            let should_exit = handle_client(handle, &mut handler);
            unsafe {
                let _ = FlushFileBuffers(handle);
                let _ = DisconnectNamedPipe(handle);
            }
            if should_exit {
                break;
            }
        } else {
            unsafe {
                let _ = CloseHandle(handle);
            }
            handle = create_restricted_pipe(&wide_name)?;
        }
    }

    unsafe {
        let _ = CloseHandle(handle);
    }

    Ok(())
}

fn create_restricted_pipe(wide_name: &[u16]) -> Result<HANDLE> {
    unsafe {
        // Restrict pipe access to the current owner/creator-owner
        let sddl = windows::core::w!("D:(A;;GA;;;OW)(A;;GA;;;CO)");
        let mut sd = PSECURITY_DESCRIPTOR::default();
        let has_sd = ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl,
            SDDL_REVISION_1,
            &mut sd,
            None,
        )
        .is_ok();

        let mut sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: if has_sd { sd.0 } else { null_mut() },
            bInheritHandle: false.into(),
        };

        let handle = CreateNamedPipeW(
            PCWSTR(wide_name.as_ptr()),
            PIPE_ACCESS_DUPLEX,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT,
            4,
            65536,
            65536,
            0,
            if has_sd { Some(&mut sa) } else { None },
        );

        if has_sd && !sd.0.is_null() {
            let _ = LocalFree(HLOCAL(sd.0));
        }

        if handle == INVALID_HANDLE_VALUE {
            anyhow::bail!("CreateNamedPipeW failed: {:?}", GetLastError());
        }
        Ok(handle)
    }
}

fn handle_client<F>(handle: HANDLE, handler: &mut F) -> bool
where
    F: FnMut(IpcCommand) -> (IpcResponse, bool),
{
    let mut read_buf = Vec::new();
    let mut chunk = [0u8; 4096];

    loop {
        let mut bytes_read = 0u32;
        let ok = unsafe { ReadFile(handle, Some(&mut chunk), Some(&mut bytes_read), None) };
        if ok.is_err() || bytes_read == 0 {
            return false;
        }
        read_buf.extend_from_slice(&chunk[..bytes_read as usize]);

        while let Some(pos) = read_buf.iter().position(|&b| b == b'\n') {
            let line: Vec<u8> = read_buf.drain(..=pos).collect();
            let line_str = String::from_utf8_lossy(&line).trim().to_string();
            if line_str.is_empty() {
                continue;
            }

            let (resp, should_exit) = match serde_json::from_str::<IpcCommand>(&line_str) {
                Ok(cmd) => match validate_command(&cmd) {
                    Ok(()) => handler(cmd),
                    Err(msg) => (
                        IpcResponse::Error {
                            code: "INVALID_COMMAND".to_string(),
                            message: msg,
                            status: None,
                        },
                        false,
                    ),
                },
                Err(e) => (
                    IpcResponse::Error {
                        code: "PARSE_ERROR".to_string(),
                        message: format!("Malformed IPC command: {}", e),
                        status: None,
                    },
                    false,
                ),
            };

            let mut out = serde_json::to_vec(&resp).unwrap_or_default();
            out.push(b'\n');

            let mut written = 0u32;
            let write_res = unsafe { WriteFile(handle, Some(&out), Some(&mut written), None) };
            if write_res.is_err() {
                return should_exit;
            }
            if should_exit {
                return true;
            }
        }
    }
}
