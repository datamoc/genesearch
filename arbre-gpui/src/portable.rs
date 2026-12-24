//! What a distributed executable needs: files found from its own location, and
//! messages that stay readable when it is started from the file explorer.

use std::path::{Path, PathBuf};

/// Folders above the executable that are searched: enough to reach the
/// repository from `target/<triple>/release`.
const LEVELS: usize = 5;

/// Finds `name` in the current folder, beside the executable or above it.
pub fn find(name: &str) -> Option<PathBuf> {
    let executable = std::env::current_exe().ok();
    let folders = std::env::current_dir().ok().into_iter().chain(
        executable
            .iter()
            .flat_map(|path| path.ancestors().skip(1).take(LEVELS))
            .map(Path::to_path_buf),
    );
    find_in(folders, name)
}

fn find_in(folders: impl Iterator<Item = PathBuf>, name: &str) -> Option<PathBuf> {
    folders
        .map(|folder| folder.join(name))
        .find(|path| path.exists())
}

#[cfg(windows)]
mod system {
    use std::ffi::c_void;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetConsoleProcessList(list: *mut u32, count: u32) -> u32;
        fn FreeConsole() -> i32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(owner: *mut c_void, text: *const u16, caption: *const u16, kind: u32)
        -> i32;
    }

    /// Whether the console was opened for this process alone, which happens
    /// when it is started from the explorer and not from a terminal.
    fn owns_console() -> bool {
        let mut processes = [0_u32; 2];
        // SAFETY: the pointer and length describe a live, writable array.
        unsafe { GetConsoleProcessList(processes.as_mut_ptr(), 2) == 1 }
    }

    pub fn close_own_console() {
        if owns_console() {
            // SAFETY: no argument; the application prints nothing after this.
            unsafe { FreeConsole() };
        }
    }

    /// Shows an error that would vanish with the console. Tells if it did.
    pub fn show_error(text: &str) -> bool {
        const ERROR_ICON: u32 = 0x10;
        if !owns_console() {
            return false;
        }
        let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<_>>();
        let (text, caption) = (wide(text), wide("Arbre généalogique"));
        // SAFETY: both strings are null-terminated and outlive the call.
        unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                ERROR_ICON,
            )
        };
        true
    }
}

#[cfg(not(windows))]
mod system {
    pub fn close_own_console() {}

    pub fn show_error(_text: &str) -> bool {
        false
    }
}

pub use system::{close_own_console, show_error};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_folder_that_has_the_file_wins() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR"));
        let folders = || [project.join("absent"), project.to_path_buf()].into_iter();
        assert_eq!(
            find_in(folders(), "Cargo.toml"),
            Some(project.join("Cargo.toml"))
        );
        assert_eq!(find_in(folders(), "absent.db"), None);
    }
}
