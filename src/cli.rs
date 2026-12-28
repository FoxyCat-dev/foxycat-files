//! CLI contract for `foxycat-files` (`SPEC-FILES-001` FR-FILES-001).

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliAction {
    Run { directory: Option<String> },
    Help,
    Version,
}

pub fn parse_args(args: &[String]) -> Result<CliAction, String> {
    match args {
        [] => Ok(CliAction::Run { directory: None }),
        [flag] if flag == "--help" || flag == "-h" => Ok(CliAction::Help),
        [flag] if flag == "--version" || flag == "-V" => Ok(CliAction::Version),
        [dir] if !dir.starts_with('-') => Ok(CliAction::Run {
            directory: Some(dir.clone()),
        }),
        _ => Err("usage: foxycat-files [directory] [--help] [--version]".to_owned()),
    }
}

pub const USAGE: &str = "foxycat-files - FoxyCat file manager (SPEC-FILES-001)

Usage:
  foxycat-files                    Open the home directory
  foxycat-files <directory>        Open a directory (~ expands to home)
  foxycat-files --help             Show this help
  foxycat-files --version          Show version
";

#[cfg(test)]
mod tests {
    use super::*;
    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|v| (*v).to_owned()).collect()
    }

    /// REQ: FR-FILES-001 — CLI accepts optional directory (including ~ and
    /// shell-metacharacter paths as literal argv), help/version, rejects extras.
    #[test]
    fn parses_cli() {
        assert_eq!(
            parse_args(&args(&[])),
            Ok(CliAction::Run { directory: None })
        );
        assert_eq!(
            parse_args(&args(&["~/Downloads"])),
            Ok(CliAction::Run {
                directory: Some("~/Downloads".into())
            })
        );
        assert_eq!(
            parse_args(&args(&["/tmp/a; rm -rf /"])),
            Ok(CliAction::Run {
                directory: Some("/tmp/a; rm -rf /".into())
            })
        );
        assert_eq!(parse_args(&args(&["--help"])), Ok(CliAction::Help));
        assert_eq!(parse_args(&args(&["-h"])), Ok(CliAction::Help));
        assert_eq!(parse_args(&args(&["--version"])), Ok(CliAction::Version));
        assert_eq!(parse_args(&args(&["-V"])), Ok(CliAction::Version));
        assert!(parse_args(&args(&["a", "b"])).is_err());
        assert!(parse_args(&args(&["--unknown"])).is_err());
    }
}
