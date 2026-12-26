//! Which AI tool started `ligma mcp`, from the programs it was started by.
//! The name an AI tool gives itself over MCP depends on how it was run, so
//! the program is trusted first, and that name only if no program is known

use std::path::Path;

/// How many shells to look past
const DEPTH: usize = 4;

/// AI tools may start servers through one of these
const SHELLS: [&str; 7] = ["cmd", "powershell", "pwsh", "sh", "bash", "zsh", "dash"];

/// The AI tool that started this process, if it's one Ligma knows. Only
/// shells are looked past: what's above another program, such as an editor
/// whose terminal an AI tool runs in, isn't the one asking
pub fn ai_tool() -> Option<&'static str> {
    let mut pid = std::process::id();
    for _ in 0..DEPTH {
        pid = platform::parent(pid)?;
        if pid == 0 {
            return None;
        }
        let exe = platform::exe_path(pid)?;
        if !SHELLS.contains(&stem(&exe).as_str()) {
            return name(&exe);
        }
    }
    None
}

/// The name of the program at `exe`, in lowercase and without .exe
fn stem(exe: &Path) -> String {
    let path = exe.to_string_lossy().to_lowercase();
    let file = path.rsplit(['/', '\\']).next().unwrap_or_default();
    file.strip_suffix(".exe").unwrap_or(file).to_owned()
}

/// The AI tool whose program is at `exe`
fn name(exe: &Path) -> Option<&'static str> {
    let path = exe.to_string_lossy().replace('\\', "/").to_lowercase();
    let stem = stem(exe);
    // Claude Desktop's program is named claude too
    if ["/anthropicclaude/", "/windowsapps/claude_", "/claude.app/"].iter().any(|part| path.contains(part)) {
        return Some("Claude Desktop");
    }
    // Claude Code's native installer keeps each version as its own file
    if stem == "claude" || path.contains("/claude/versions/") {
        return Some("Claude Code");
    }
    // On macOS, editors start servers from helper apps inside their own
    let apps = [("visual studio code", "Visual Studio Code"), ("cursor", "Cursor"), ("windsurf", "Windsurf"), ("antigravity", "Antigravity")];
    if let Some((_, tool)) = apps.iter().find(|(app, _)| path.contains(&format!("/{app}.app/"))) {
        return Some(tool);
    }
    match stem.as_str() {
        "codex" => Some("Codex"),
        "cursor" => Some("Cursor"),
        "code" | "code - insiders" => Some("Visual Studio Code"),
        "windsurf" => Some("Windsurf"),
        "antigravity" => Some("Antigravity"),
        "gemini" => Some("Gemini CLI"),
        _ => None,
    }
}

#[cfg(windows)]
mod platform {
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    use windows::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_core::PWSTR;

    pub(super) fn parent(pid: u32) -> Option<u32> {
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut found = None;
            let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
            while more {
                if entry.th32ProcessID == pid {
                    found = Some(entry.th32ParentProcessID);
                    break;
                }
                more = Process32NextW(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
            found
        }
    }

    pub(super) fn exe_path(pid: u32) -> Option<PathBuf> {
        unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
            let mut buffer = [0u16; 1024];
            let mut len = buffer.len() as u32;
            let read = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len);
            let _ = CloseHandle(process);
            read.ok()?;
            Some(std::ffi::OsString::from_wide(&buffer[..len as usize]).into())
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use std::path::PathBuf;

    pub(super) fn parent(pid: u32) -> Option<u32> {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
        let read = unsafe { libc::proc_pidinfo(pid as i32, libc::PROC_PIDTBSDINFO, 0, (&mut info as *mut libc::proc_bsdinfo).cast(), size) };
        (read == size).then_some(info.pbi_ppid)
    }

    pub(super) fn exe_path(pid: u32) -> Option<PathBuf> {
        let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        let len = unsafe { libc::proc_pidpath(pid as i32, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
        if len <= 0 {
            return None;
        }
        buffer.truncate(len as usize);
        Some(PathBuf::from(String::from_utf8(buffer).ok()?))
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::path::PathBuf;

    pub(super) fn parent(pid: u32) -> Option<u32> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // After the name, which may hold spaces and parentheses: state, then
        // the parent
        stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
    }

    pub(super) fn exe_path(pid: u32) -> Option<PathBuf> {
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_ai_tools_by_their_program() {
        let named = |path: &str| name(Path::new(path));
        assert_eq!(named(r"C:\Users\a\.local\bin\claude.exe"), Some("Claude Code"));
        assert_eq!(named("/home/a/.local/share/claude/versions/2.1.3"), Some("Claude Code"));
        assert_eq!(named(r"C:\Users\a\AppData\Local\AnthropicClaude\app-1.0.0\claude.exe"), Some("Claude Desktop"));
        assert_eq!(named("/Applications/Claude.app/Contents/MacOS/Claude"), Some("Claude Desktop"));
        assert_eq!(named(r"C:\Program Files\Microsoft VS Code\Code.exe"), Some("Visual Studio Code"));
        assert_eq!(named("/Applications/Cursor.app/Contents/Frameworks/Cursor Helper (Plugin).app/Contents/MacOS/Cursor Helper (Plugin)"), Some("Cursor"));
        assert_eq!(named("/usr/local/bin/codex"), Some("Codex"));
        assert_eq!(named(r"C:\Program Files\nodejs\node.exe"), None);
        assert_eq!(named(r"C:\Windows\System32\cmd.exe"), None);
    }

    #[test]
    fn finds_a_parent() {
        assert!(platform::parent(std::process::id()).is_some_and(|pid| pid != 0));
    }
}
