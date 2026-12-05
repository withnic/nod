//! Optional parent-console attachment for the Windows GUI executable.

#[cfg(windows)]
#[link(name = "kernel32")]
extern "system" {
    fn AttachConsole(process_id: u32) -> i32;
}

pub fn attach_parent_console() {
    #[cfg(windows)]
    {
        const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
        // SAFETY: The function takes only a process ID. Windows sets up the
        // standard handles on attachment and preserves inherited redirects.
        // Failure is expected with no parent console or an existing console.
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn attaching_is_safe_with_or_without_a_parent_console() {
        super::attach_parent_console();
    }
}
