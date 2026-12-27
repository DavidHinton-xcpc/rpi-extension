//! The native startup options shared by both terminal entry points.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};

use rpi_extcore::host::NativeStartupOptions;

#[derive(Default)]
pub(crate) struct LaunchOptions {
    pub(crate) initial: crate::initial::Arguments,
    pub(crate) fullscreen: Option<bool>,
    pub(crate) footer: crate::footer::Mode,
    pub(crate) theme: Option<String>,
    pub(crate) no_themes: bool,
    pub(crate) verbose: bool,
    pub(crate) session_dir: Option<PathBuf>,
    pub(crate) native: NativeStartupOptions,
    pub(crate) child: rpi_extcore::host::NativeLaunch,
    pub(crate) resource_config: Option<PathBuf>,
    pub(crate) transition: Option<PathBuf>,
    pub(crate) selection: Option<crate::Open>,
    pub(crate) fork_entry: Option<String>,
    pub(crate) fork_at: Option<bool>,
}

impl LaunchOptions {
    /// Read only built-in startup flags from the host's argv. Extension flags
    /// such as `--permission-gate` and `--bypass` come from the SDK instead.
    pub(crate) fn from_host_args(args: impl IntoIterator<Item = OsString>) -> Result<Self, String> {
        let mut options = Self::default();
        let mut args = args.into_iter().peekable();
        while let Some(arg) = args.next() {
            if arg == "--" {
                // The native parser can still interpret flags in the tail.
                // Do not allow an option or a credential to become a prompt.
                for value in args {
                    if is_flag_shaped(&value) {
                        return Err("flags after -- are ambiguous with --tui".into());
                    }
                    options.initial.push(value)?;
                }
                break;
            }
            if options.parse_builtin(&arg, &mut args)? {
                continue;
            }
            if !is_flag_shaped(&arg) {
                options.initial.push(arg)?;
                continue;
            }
            // Native extension flags consume an optional separated value.
            // Never treat that value as user input, even for a plugin whose
            // flags this frontend doesn't know about.
            let (_, inline) = split_option(&arg)?;
            if inline.is_none()
                && args.peek().is_some_and(|value| {
                    !is_flag_shaped(value) && !value.as_encoded_bytes().starts_with(b"@")
                })
            {
                args.next();
            }
        }
        Ok(options)
    }

    /// Consume a standalone startup option, leaving other TUI options for its parser.
    pub(crate) fn parse_option(
        &mut self,
        arg: &OsStr,
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, String> {
        let (flag, inline) = split_option(arg)?;
        let slot = match flag.to_str() {
            Some("--permission-gate") => &mut self.native.permission_gate,
            Some("--bypass") => &mut self.native.bypass,
            _ => return self.parse_builtin(arg, args),
        };
        *slot = match inline {
            None => true,
            Some(value) if value.eq_ignore_ascii_case("true") => true,
            Some(value) if value.eq_ignore_ascii_case("false") => false,
            _ => return Err(format!("{} expects true or false", flag.to_string_lossy())),
        };
        Ok(true)
    }

    fn parse_builtin(
        &mut self,
        arg: &OsStr,
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, String> {
        let (flag, inline) = split_option(arg)?;
        let Some(flag) = flag.to_str() else {
            return Ok(false);
        };
        let mut value = || {
            inline
                .map(OsStr::to_os_string)
                .or_else(|| args.next().filter(|next| !is_flag_shaped(next)))
                .ok_or_else(|| format!("{flag} requires a value"))
        };
        let mut text = || {
            value()?
                .into_string()
                .map_err(|_| format!("{flag} requires a UTF-8 value"))
        };
        let native = &mut self.native;
        match flag {
            "--continue" | "-c" | "--session" | "--session-id" | "--fork" | "--resume" | "-r" => {
                if self.selection.is_some() {
                    return Err("choose one startup session selection".into());
                }
                self.selection = Some(match flag {
                    "--continue" | "-c" => crate::Open::Latest,
                    "--session" => crate::Open::Selector(text()?),
                    "--session-id" => crate::Open::Saved(text()?),
                    "--fork" => crate::Open::Fork {
                        selector: text()?,
                        entry: None,
                        at: false,
                    },
                    _ => crate::Open::Picker,
                });
            }
            "--fork-entry" => {
                let id = text()?;
                if id.trim().is_empty() || id.chars().any(char::is_control) || id.len() > 512 {
                    return Err("--fork-entry requires a nonempty entry ID".into());
                }
                if self.fork_entry.replace(id).is_some() {
                    return Err("duplicate --fork-entry".into());
                }
            }
            "--fork-position" => {
                let at = match text()?.to_ascii_lowercase().as_str() {
                    "at" => true,
                    "before" => false,
                    _ => return Err("--fork-position expects at or before".into()),
                };
                if self.fork_at.replace(at).is_some() {
                    return Err("duplicate --fork-position".into());
                }
            }
            "--tui-mode" => {
                self.fullscreen = Some(crate::fullscreen(&text()?.to_ascii_lowercase())?)
            }
            "--theme" => self.theme = Some(text()?),
            "--no-themes" => self.no_themes = true,
            "--verbose" => self.verbose = true,
            "--tui-footer" => self.footer = crate::footer::Mode::parse(&text()?)?,
            "--session-dir" => {
                let path = value()?;
                if path.is_empty() {
                    return Err("--session-dir requires a nonempty path".into());
                }
                self.session_dir = Some(path.into());
            }
            "--name" | "-n" => self.child.name = Some(text()?),
            "--timeout" => {
                self.child.timeout_seconds = Some(
                    text()?
                        .parse::<u64>()
                        .ok()
                        .filter(|n| *n > 0)
                        .ok_or("--timeout requires a positive integer number of seconds")?,
                );
            }
            "--stream-idle-timeout" => {
                self.child.stream_idle_seconds = Some(text()?.parse::<u64>().map_err(|_| {
                    "--stream-idle-timeout requires a non-negative integer number of seconds"
                })?);
            }
            "--model" => native.model = Some(text()?),
            "--provider" => native.provider = Some(text()?),
            "--models" => native.models = Some(text()?),
            "--base-url" => native.base_url = Some(text()?),
            "--thinking" => native.thinking = Some(text()?),
            "--system-prompt" => native.system_prompt = Some(text()?),
            "--append-system-prompt" => native.append_system_prompts.push(text()?),
            "--local-only" => native.local_only = true,
            "--project-only" | "--package-only" => native.project_only = true,
            "--offline" => native.offline = true,
            "--approve" | "-a" => native.project_approved = Some(true),
            "--no-approve" | "-na" => native.project_approved = Some(false),
            "--no-extensions" | "-ne" => native.no_extensions = true,
            "--no-skills" | "-ns" => native.no_skills = true,
            "--exclude-skills" => {
                let names = text()?;
                if !names.split(',').any(|name| !name.trim().is_empty()) {
                    return Err("--exclude-skills requires at least one name".into());
                }
                let excluded = native.exclude_skills.get_or_insert_with(String::new);
                if !excluded.is_empty() {
                    excluded.push(',');
                }
                excluded.push_str(&names);
            }
            "--no-prompt-templates" | "-np" => native.no_prompt_templates = true,
            "--no-context-files" | "-nc" => native.no_context_files = true,
            "--no-tools" | "-nt" => native.no_tools = true,
            "--no-builtin-tools" | "-nbt" => native.no_builtin_tools = true,
            "--native-durable" => native.native_durable = Some(true),
            "--no-native-durable" => native.native_durable = Some(false),
            "--tools" | "-t" => native.tools = Some(text()?),
            "--exclude-tools" | "-xt" => native.exclude_tools = Some(text()?),
            "--extension" | "-e" => native.extensions.push(value()?.into()),
            "--extensions-dir" | "-ed" => native.extension_dirs.push(value()?.into()),
            "--skill" => native.skills.push(value()?.into()),
            "--prompt-template" => native.prompt_templates.push(value()?.into()),
            "--resource-config" => self.resource_config = Some(value()?.into()),
            "--resource-transition" => self.transition = Some(value()?.into()),
            "--no-session" => native.no_session = true,
            "--mini" => {
                native.mini = true;
                native.no_session = true;
            }
            "--api-key" => {
                native.api_key = Some(rpi_extcore::host::StartupCredential::new(text()?)?)
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

pub(crate) fn read_resource_config(
    path: &Path,
) -> Result<rpi_extcore::resources::ResourceSelection, String> {
    let selection: rpi_extcore::resources::ResourceSelection = read_resource_file(path)?;
    selection.validate().map_err(|error| error.to_string())?;
    Ok(selection)
}

pub(crate) fn read_resource_file<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    use rpi_extcore::resources::MAX_CONFIG_BYTES;
    let file = std::fs::File::open(path)
        .map_err(|error| format!("could not open --resource-config: {error}"))?;
    let mut bytes = Vec::new();
    file.take((MAX_CONFIG_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read --resource-config: {error}"))?;
    if bytes.len() > MAX_CONFIG_BYTES {
        return Err("--resource-config exceeds 64 KiB".into());
    }
    serde_json::from_slice(&bytes).map_err(|error| {
        format!(
            "invalid --resource-config at line {}, column {}",
            error.line(),
            error.column()
        )
    })
}

fn is_flag_shaped(arg: &OsStr) -> bool {
    arg.as_encoded_bytes().starts_with(b"-") && arg != "-"
}

fn split_option(arg: &OsStr) -> Result<(&OsStr, Option<&OsStr>), String> {
    let bytes = arg.as_encoded_bytes();
    if bytes.starts_with(b"--") && bytes.contains(&b'=') {
        let text = arg
            .to_str()
            .ok_or("pass non-UTF-8 paths as separate arguments")?;
        if let Some((flag, value)) = text.split_once('=') {
            return Ok((OsStr::new(flag), Some(OsStr::new(value))));
        }
    }
    Ok((arg, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn startup_messages_exclude_launcher_flags_and_credential_values() {
        let options = LaunchOptions::from_host_args(
            [
                "--tui",
                "--tui-screen",
                "regular",
                "--extension",
                "plugin.dylib",
                "--vendor-token",
                "private",
                "--other=private",
                "--api-key",
                "secret",
                "--model",
                "test",
                "--tui-mode=regular",
                "first",
                "second",
            ]
            .map(Into::into),
        )
        .unwrap();
        assert_eq!(options.fullscreen, Some(false));
        let messages = options.initial.prepare(Path::new(".")).unwrap();
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0]["message"], "first");
        assert_eq!(messages[1]["message"], "second");
    }

    #[test]
    fn native_skill_exclusions_survive_both_launch_paths() {
        let flags =
            ["--exclude-skills", "mail,goal", "--exclude-skills=review"].map(OsString::from);
        let hosted = LaunchOptions::from_host_args(flags.clone()).unwrap();
        let mut standalone = LaunchOptions::default();
        let mut args = flags.into_iter();
        while let Some(arg) = args.next() {
            assert!(standalone.parse_option(&arg, &mut args).unwrap());
        }
        for options in [hosted, standalone] {
            assert_eq!(
                options.native.exclude_skills.as_deref(),
                Some("mail,goal,review")
            );
        }
        assert!(LaunchOptions::from_host_args(["--exclude-skills= ,".into()]).is_err());
    }

    #[test]
    fn theme_flags_do_not_change_native_session_options() {
        let options =
            LaunchOptions::from_host_args(["--theme=light", "--no-themes"].map(Into::into))
                .unwrap();
        assert_eq!(options.theme.as_deref(), Some("light"));
        assert!(options.no_themes);
        assert!(options.native == NativeStartupOptions::default());
        assert!(LaunchOptions::from_host_args(["--theme", "--offline"].map(Into::into)).is_err());
    }

    #[test]
    fn host_preserves_scope_and_explicit_resource_paths() {
        let options = LaunchOptions::from_host_args(
            [
                "--tui=resume",
                "--session-dir",
                "journal path",
                "--model=fixture/model",
                "--provider",
                "fixture",
                "--local-only",
                "--package-only",
                "--offline",
                "-a",
                "-na",
                "-nt",
                "-e",
                "tui.dylib",
                "--extension=gate.dylib",
                "--bypass",
                "--permission-gate",
            ]
            .map(OsString::from),
        )
        .unwrap();
        assert_eq!(options.session_dir, Some("journal path".into()));
        assert_eq!(options.native.model.as_deref(), Some("fixture/model"));
        assert_eq!(options.native.provider.as_deref(), Some("fixture"));
        assert!(options.native.local_only && options.native.project_only && options.native.offline);
        assert!(options.native.no_tools);
        assert_eq!(options.native.project_approved, Some(false));
        assert_eq!(
            options.native.extensions,
            [PathBuf::from("tui.dylib"), PathBuf::from("gate.dylib")]
        );
        assert!(!options.native.bypass && !options.native.permission_gate);
    }

    #[test]
    fn flag_shaped_values_and_unsupported_constraints_do_not_change_scope() {
        let options = LaunchOptions::from_host_args(
            ["--unrelated=--approve", "--model=--no-tools"].map(OsString::from),
        )
        .unwrap();
        assert_eq!(options.native.model.as_deref(), Some("--no-tools"));
        assert_eq!(options.native.project_approved, None);
        assert!(!options.native.no_tools);
        for args in [
            ["--provider", "--offline"],
            ["--", "--no-approve"],
            ["--continue", "--resume"],
        ] {
            assert!(LaunchOptions::from_host_args(args.map(OsString::from)).is_err());
        }
    }

    #[test]
    fn native_deadlines_and_names_are_options_even_before_positional_prompts() {
        let args = [
            "--stream-idle-timeout",
            "0",
            "--timeout=45",
            "-n",
            "@title",
            "message",
        ];
        let launch = LaunchOptions::from_host_args(args.map(Into::into)).unwrap();
        assert_eq!(launch.child.stream_idle_seconds, Some(0));
        assert_eq!(launch.child.timeout_seconds, Some(45));
        assert_eq!(launch.child.name.as_deref(), Some("@title"));
        assert_eq!(launch.initial.prepare(Path::new(".")).unwrap().len(), 1);
        for arg in ["--timeout=0", "--timeout=-1", "--stream-idle-timeout=1.5"] {
            assert!(LaunchOptions::from_host_args([arg.into()]).is_err());
        }
    }

    #[test]
    fn explicit_fork_cut_requires_one_valid_entry_and_a_persistent_source() {
        for args in [
            vec!["--fork-entry", "entry"],
            vec!["--fork=session", "--fork-position=at"],
            vec!["--fork=session", "--fork-entry="],
            vec!["--fork=session", "--fork-entry=e", "--fork-entry=second"],
            vec![
                "--fork=session",
                "--fork-entry=e",
                "--fork-position=unknown",
            ],
            vec!["--fork=session", "--fork-entry=e", "--mini"],
        ] {
            let parsed = LaunchOptions::from_host_args(args.into_iter().map(Into::into));
            if let Ok(launch) = parsed {
                let mut options = crate::Options {
                    launch,
                    ..Default::default()
                };
                assert!(options.finish_launch().is_err());
            }
        }
    }

    #[test]
    fn standalone_permissions_are_explicit() {
        let mut options = LaunchOptions::default();
        let mut args = [
            "--permission-gate",
            "--bypass=false",
            "--session-dir=storage",
        ]
        .map(OsString::from)
        .into_iter();
        while let Some(arg) = args.next() {
            assert!(options.parse_option(&arg, &mut args).unwrap());
        }
        assert!(options.native.permission_gate && !options.native.bypass);
        assert_eq!(options.session_dir, Some("storage".into()));
    }
}
