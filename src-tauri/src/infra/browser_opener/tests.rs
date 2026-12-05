use super::*;
use crate::infra::process_test::compile_program;
use std::time::{Duration, Instant};

#[test]
fn opens_a_single_url_argument_using_the_platform_launcher_contract() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("argv");
    let partial = dir.path().join("argv.partial");
    let source = format!(
        r#"
fn main() {{
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::fs::write({partial:?}, args.join("\n")).unwrap();
    std::fs::rename({partial:?}, {output:?}).unwrap();
}}
"#
    );
    let program = compile_program(dir.path(), "fake_browser", &source);
    let opener = BrowserOpener::new(&program);
    let url = "https://github.com/o/r/pull/7?x=1&y=%20";
    let default = BrowserOpener::default();
    let command = default.command(url);
    #[cfg(target_os = "windows")]
    assert_eq!(command.get_program(), "rundll32.exe");
    #[cfg(target_os = "macos")]
    assert_eq!(command.get_program(), "/usr/bin/open");
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    assert_eq!(command.get_program(), "xdg-open");

    for url in ["https://github.com.evil.example/", "http://github.com/o/r"] {
        assert!(matches!(opener.open(url), Err(AppError::InvalidInput(_))));
    }
    assert!(!output.exists());
    opener.open(url).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !output.is_file() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let expected = if cfg!(windows) {
        format!("url.dll,FileProtocolHandler\n{url}")
    } else {
        url.into()
    };
    assert_eq!(std::fs::read_to_string(output).unwrap(), expected);
    assert!(matches!(
        BrowserOpener::new(dir.path().join("missing")).open(url),
        Err(AppError::Io(_))
    ));
}
