//! Headless CLI flags that must return without opening a window.

/// True when the process should print help and exit.
pub fn wants_help(args: &[String]) -> bool {
    args.iter().any(|arg| arg == "--help" || arg == "-h")
}

/// Usage text for `--help` / `-h`. Does not include a trailing newline.
pub fn help_text() -> &'static str {
    "\
Omadesign — native Linux studio for design, layout, painting, photography, and motion

Usage:
  omadesign [OPTIONS] [FILE...]

Headless:
  -h, --help                 Print this help and exit
  -V, --version              Print the version and exit
      --inspect FILE         Print document or photo metadata as JSON
      --convert FILE --output FILE
                             Convert a document or photo
      --agent-docs [TOPIC]   Print version-matched docs (index, manual, layout, formats, plugins)
      --agent-skill          Print the create skill
      --list-plugins         List installed plugins
      --list-shots           List preview shot names

Open files in the desktop studio when no headless flag is given."
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_flags_are_recognized_without_other_args() {
        assert!(wants_help(&["--help".into()]));
        assert!(wants_help(&["-h".into()]));
        assert!(wants_help(&["file.oma".into(), "--help".into()]));
        assert!(!wants_help(&[]));
        assert!(!wants_help(&["--version".into()]));
        assert!(!wants_help(&["--inspect".into(), "art.psd".into()]));
    }

    #[test]
    fn help_text_lists_headless_exits() {
        let text = help_text();
        assert!(text.contains("--help"));
        assert!(text.contains("--version"));
        assert!(text.contains("--inspect"));
        assert!(text.contains("--convert"));
        assert!(text.lines().count() > 5);
    }
}
