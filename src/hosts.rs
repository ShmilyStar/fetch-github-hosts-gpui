use std::fs;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Build a Command whose child process gets no console window.
#[cfg(target_os = "windows")]
fn hidden_command(program: &str) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut command = std::process::Command::new(program);
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

/// Copy `src` over `dst` with an elevated, hidden `cmd.exe` child (Windows).
///
/// ShellExecuteExW with the `runas` verb triggers the UAC prompt (the only
/// visible surface, which Windows does not allow suppressing) and launches
/// `cmd /c copy` with `SW_HIDE`, so no PowerShell or console window appears.
#[cfg(target_os = "windows")]
fn elevated_copy_file(src: &str, dst: &str) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, WaitForSingleObject, INFINITE,
    };
    use windows_sys::Win32::UI::Shell::{
        ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    };

    fn wide(value: &str) -> Vec<u16> {
        std::ffi::OsStr::new(value)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let verb = wide("runas");
    let file = wide("cmd.exe");
    let params = wide(&format!("/c copy /y \"{}\" \"{}\"", src, dst));

    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = params.as_ptr();
    info.nShow = 0; // SW_HIDE

    let launched = unsafe { ShellExecuteExW(&mut info) };
    if launched == 0 {
        let code = unsafe { GetLastError() };
        if code == 1223 {
            // ERROR_CANCELLED: the user dismissed the UAC prompt.
            return Err("USER_CANCELLED".to_string());
        }
        return Err(format!(
            "Failed to request elevation (Win32 error {})",
            code
        ));
    }

    if info.hProcess.is_null() {
        return Err("Failed to start elevated copy process".to_string());
    }

    let handle = info.hProcess;
    let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
    let mut exit_code: u32 = 1;
    let got_code = unsafe { GetExitCodeProcess(handle, &mut exit_code) };
    unsafe { CloseHandle(handle) };

    if wait != 0 {
        return Err(format!(
            "Failed waiting for elevated copy (wait={})",
            wait
        ));
    }
    if got_code == 0 || exit_code != 0 {
        return Err(format!(
            "Failed to write hosts (elevated exit code {})",
            exit_code
        ));
    }

    Ok(())
}

/// Track whether we've already granted elevated privileges this session
static PRIVILEGES_GRANTED: AtomicBool = AtomicBool::new(false);

/// Sudoers temp file path
#[cfg(target_os = "macos")]
const SUDOERS_TEMP: &str = "/etc/sudoers.d/fgh-temp";

/// Ensure we have passwordless sudo for FGH operations (macOS only)
#[cfg(target_os = "macos")]
pub fn ensure_elevated() -> Result<bool, String> {
    if PRIVILEGES_GRANTED.load(Ordering::Relaxed) {
        return Ok(true);
    }

    let username = std::env::var("USER").unwrap_or_else(|_| "root".to_string());

    let sudoers_content = format!(
        "{} ALL=(ALL) NOPASSWD: /usr/bin/tee /etc/hosts, /bin/cp * /etc/hosts, /usr/bin/killall -HUP mDNSResponder, /usr/bin/dscacheutil -flushcache",
        username
    );

    let script = format!(
        "do shell script \"echo '{}' > {} && chmod 440 {}\" with administrator privileges",
        sudoers_content, SUDOERS_TEMP, SUDOERS_TEMP
    );

    let output = std::process::Command::new("osascript")
        .arg("-e")
        .arg(&script)
        .output()
        .map_err(|e| format!("Failed to request privileges: {}", e))?;

    if output.status.success() {
        PRIVILEGES_GRANTED.store(true, Ordering::Relaxed);
        Ok(true)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        if stderr.contains("User canceled") || stderr.contains("cancelled") {
            Err("USER_CANCELLED".to_string())
        } else {
            Err(format!("Failed to grant privileges: {}", stderr))
        }
    }
}

/// Clean up the temporary sudoers file on app exit (macOS only)
#[cfg(target_os = "macos")]
pub fn cleanup_privileges() {
    if PRIVILEGES_GRANTED.load(Ordering::Relaxed) {
        let _ = std::process::Command::new("sudo")
            .arg("rm")
            .arg("-f")
            .arg(SUDOERS_TEMP)
            .output();
        PRIVILEGES_GRANTED.store(false, Ordering::Relaxed);
    }
}

/// Get the system hosts file path
pub fn hosts_path() -> String {
    #[cfg(target_os = "windows")]
    {
        let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        format!("{}\\System32\\drivers\\etc\\hosts", system_root)
    }
    #[cfg(not(target_os = "windows"))]
    {
        "/etc/hosts".to_string()
    }
}

/// Strip UTF-8 BOM if present.
fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        &bytes[3..]
    } else {
        bytes
    }
}

/// Decode hosts file bytes into a String.
///
/// Never fails solely due to non-UTF-8 encoding. Order:
/// 1. Strict UTF-8
/// 2. GB18030 (common on Chinese Windows ANSI / CP936 hosts)
/// 3. Lossy UTF-8 (last resort so sync is never blocked by encoding)
fn decode_hosts_bytes(bytes: &[u8]) -> String {
    let bytes = strip_utf8_bom(bytes);

    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }

    let (decoded, _, had_errors) = encoding_rs::GB18030.decode(bytes);
    if !had_errors {
        return decoded.into_owned();
    }

    String::from_utf8_lossy(bytes).into_owned()
}

fn read_hosts_content(path: &str) -> Result<String, String> {
    let bytes = fs::read(path).map_err(|e| format!("读取hosts文件失败: {}", e))?;
    Ok(decode_hosts_bytes(&bytes))
}

/// Read the hosts file and remove any existing fetch-github-hosts entries
pub fn get_clean_hosts() -> Result<String, String> {
    let path = hosts_path();
    let content = read_hosts_content(&path)?;

    let mut result = String::new();
    let mut in_block = false;
    let newline = newline_char();

    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed == "# fetch-github-hosts begin" {
            in_block = true;
            continue;
        }
        if in_block {
            if trimmed.starts_with("# fetch-github-hosts end") {
                in_block = false;
                continue;
            }
            continue;
        }
        result.push_str(line);
        result.push_str(newline);
    }

    Ok(result)
}

/// Write content to the system hosts file (with elevation if needed)
pub fn write_hosts(content: &str) -> Result<(), String> {
    let path = hosts_path();
    if fs::write(&path, content).is_ok() {
        return Ok(());
    }
    write_hosts_elevated(content, &path)
}

/// Write hosts file with elevated privileges using OS-specific mechanisms
fn write_hosts_elevated(content: &str, hosts_path: &str) -> Result<(), String> {
    let temp_dir = std::env::temp_dir();
    let temp_path = temp_dir.join("fgh_hosts_temp.txt");
    let temp_path_str = temp_path.to_string_lossy().to_string();

    let mut temp_file = fs::File::create(&temp_path)
        .map_err(|e| format!("Failed to create temp file: {}", e))?;
    temp_file
        .write_all(content.as_bytes())
        .map_err(|e| format!("Failed to write temp file: {}", e))?;
    drop(temp_file);

    #[cfg(target_os = "macos")]
    {
        ensure_elevated()?;

        let output = std::process::Command::new("sudo")
            .arg("cp")
            .arg(&temp_path_str)
            .arg(hosts_path)
            .output()
            .map_err(|e| format!("Failed to copy hosts: {}", e))?;

        let _ = fs::remove_file(&temp_path);

        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(format!("Failed to write hosts (elevated): {}", stderr))
        }
    }

    #[cfg(target_os = "linux")]
    {
        let output = std::process::Command::new("pkexec")
            .arg("cp")
            .arg(&temp_path_str)
            .arg(hosts_path)
            .output()
            .map_err(|e| format!("Failed to run pkexec: {}", e))?;

        let _ = fs::remove_file(&temp_path);

        if output.status.success() {
            Ok(())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(format!("Failed to write hosts (elevated): {}", stderr))
        }
    }

    #[cfg(target_os = "windows")]
    {
        // Hidden `cmd /c copy` under UAC; no PowerShell window is created.
        let result = elevated_copy_file(&temp_path_str, hosts_path);
        let _ = fs::remove_file(&temp_path);
        result
    }
}

/// Open the system hosts file with the OS default handler.
pub fn open_hosts_file() -> Result<(), String> {
    let path = hosts_path();

    #[cfg(target_os = "windows")]
    {
        // Notepad is deterministic for a file without extension; explorer (the
        // shell default handler) is kept as a fallback. Neither shows a console.
        if std::process::Command::new("notepad.exe")
            .arg(&path)
            .spawn()
            .is_ok()
        {
            return Ok(());
        }
        std::process::Command::new("explorer.exe")
            .arg(&path)
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Failed to open hosts file: {}", e))
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("Failed to open hosts file: {}", e))?;
        Ok(())
    }

    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(&path)
            .spawn()
            .map_err(|e| format!("Failed to open hosts file: {}", e))?;
        Ok(())
    }
}

/// Clean fetch-github-hosts entries from hosts file and write back
pub fn flush_clean_hosts() -> Result<(), String> {
    let clean = get_clean_hosts()?;
    write_hosts(&clean)
}

/// Check if we have read/write permission to the hosts file
pub fn check_hosts_permission() -> Result<bool, String> {
    let path = hosts_path();
    match fs::OpenOptions::new().read(true).write(true).open(&path) {
        Ok(_) => Ok(true),
        Err(e) => {
            let msg = e.to_string();
            if msg.contains("Permission denied") || msg.contains("Access is denied") {
                Ok(false)
            } else {
                Err(format!("检查权限失败: {}", e))
            }
        }
    }
}

/// Get the newline character for the current platform
pub fn newline_char() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "\r\n"
    }
    #[cfg(not(target_os = "windows"))]
    {
        "\n"
    }
}

/// Flush the system DNS cache
pub fn flush_dns_cache() -> Result<String, String> {
    #[cfg(target_os = "macos")]
    {
        ensure_elevated()?;

        let _ = std::process::Command::new("sudo")
            .arg("dscacheutil")
            .arg("-flushcache")
            .output();

        let output = std::process::Command::new("sudo")
            .arg("killall")
            .arg("-HUP")
            .arg("mDNSResponder")
            .output()
            .map_err(|e| format!("Failed to flush DNS: {}", e))?;

        if output.status.success() {
            Ok("DNS cache flushed successfully".to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(format!("Failed to flush DNS: {}", stderr))
        }
    }

    #[cfg(target_os = "linux")]
    {
        let output = std::process::Command::new("systemd-resolve")
            .arg("--flush-caches")
            .output();

        if let Ok(out) = output {
            if out.status.success() {
                return Ok("DNS cache flushed (systemd-resolved)".to_string());
            }
        }

        let output = std::process::Command::new("resolvectl")
            .arg("flush-caches")
            .output();

        if let Ok(out) = output {
            if out.status.success() {
                return Ok("DNS cache flushed (resolvectl)".to_string());
            }
        }

        let _ = std::process::Command::new("pkexec")
            .arg("service")
            .arg("nscd")
            .arg("restart")
            .output();

        Ok("DNS cache flush attempted".to_string())
    }

    #[cfg(target_os = "windows")]
    {
        let output = hidden_command("ipconfig")
            .arg("/flushdns")
            .output()
            .map_err(|e| format!("Failed to flush DNS: {}", e))?;

        if output.status.success() {
            Ok("DNS cache flushed successfully".to_string())
        } else {
            let stderr = String::from_utf8_lossy(&output.stderr);
            Err(format!("Failed to flush DNS: {}", stderr))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_utf8_ascii() {
        let input = b"127.0.0.1 localhost\n";
        assert_eq!(decode_hosts_bytes(input), "127.0.0.1 localhost\n");
    }

    #[test]
    fn decode_strips_utf8_bom() {
        let mut input = vec![0xEF, 0xBB, 0xBF];
        input.extend_from_slice(b"127.0.0.1 localhost\n");
        assert_eq!(decode_hosts_bytes(&input), "127.0.0.1 localhost\n");
    }

    #[test]
    fn decode_utf8_chinese_comments() {
        let input = "127.0.0.1 example.com # 测试\n".as_bytes();
        assert_eq!(
            decode_hosts_bytes(input),
            "127.0.0.1 example.com # 测试\n"
        );
    }

    #[test]
    fn decode_gbk_chinese_comments() {
        let mut input = b"127.0.0.1 example.com # ".to_vec();
        input.extend_from_slice(&[0xB2, 0xE2, 0xCA, 0xD4]);
        input.push(b'\n');

        let decoded = decode_hosts_bytes(&input);
        assert!(decoded.contains("127.0.0.1 example.com"));
        assert!(decoded.contains("测试"));
    }

    #[test]
    fn decode_invalid_utf8_never_panics() {
        let input = b"127.0.0.1 localhost # \xFF\xFE bad\n";
        let decoded = decode_hosts_bytes(input);
        assert!(decoded.contains("127.0.0.1 localhost"));
    }

    #[test]
    fn strip_bom_helper() {
        assert_eq!(strip_utf8_bom(&[0xEF, 0xBB, 0xBF, b'a']), b"a");
        assert_eq!(strip_utf8_bom(b"abc"), b"abc");
        assert_eq!(strip_utf8_bom(&[]), &[] as &[u8]);
    }
}
