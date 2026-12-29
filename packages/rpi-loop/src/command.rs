use std::time::Duration;

pub(crate) const LIFETIME: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const DEFAULT_INTERVAL: Duration = Duration::from_secs(10 * 60);
const MAX_PROMPT_BYTES: usize = 25_000;

pub(crate) const HELP: &str = "\
/loop 5m <prompt>          Run a prompt every 5 minutes
/loop <prompt>             Run every 10 minutes
/loop <prompt> every 2 hours
/loop list                 List scheduled prompts (also /loop)
/loop cancel <id|all>      Cancel future runs
/loop help                 Show this help";

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Command<'a> {
    List,
    Cancel(Option<u64>),
    Help,
    Schedule { interval: Duration, prompt: &'a str },
}

pub(crate) fn parse(args: &str) -> Result<Command<'_>, &'static str> {
    let args = args.trim();
    let (first, rest) = args.split_once(char::is_whitespace).unwrap_or((args, ""));
    let rest = rest.trim();
    match (first, rest) {
        ("" | "list" | "status", "") => return Ok(Command::List),
        ("help", "") => return Ok(Command::Help),
        ("cancel" | "stop", "all") => return Ok(Command::Cancel(None)),
        ("cancel" | "stop", id) => {
            return id
                .parse::<u64>()
                .map(|id| Command::Cancel(Some(id)))
                .map_err(|_| "Usage: /loop cancel <id|all>");
        }
        _ => {}
    }
    let (interval, prompt) = if let Some((number, unit)) = leading_interval(first) {
        (parse_interval(number, unit)?, rest)
    } else if let Some((prompt, number, unit)) = trailing_interval(args) {
        (parse_interval(number, unit)?, prompt)
    } else {
        (DEFAULT_INTERVAL, args)
    };
    if prompt.is_empty() {
        return Err("Provide a prompt after the interval. Example: /loop 5m check the deploy");
    }
    if prompt.len() > MAX_PROMPT_BYTES {
        return Err("Loop prompts are limited to 25,000 bytes");
    }
    Ok(Command::Schedule { interval, prompt })
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn leading_interval(token: &str) -> Option<(&str, u64)> {
    let (number, unit) = token.split_at_checked(token.len().checked_sub(1)?)?;
    digits(number).then_some((number, unit_seconds(unit)?))
}

fn trailing_interval(args: &str) -> Option<(&str, &str, u64)> {
    let (rest, unit) = split_last(args)?;
    let (rest, number) = split_last(rest)?;
    let (prompt, every) = split_last(rest)?;
    (every == "every" && digits(number)).then_some((prompt, number, unit_seconds(unit)?))
}

fn split_last(text: &str) -> Option<(&str, &str)> {
    text.rsplit_once(char::is_whitespace)
        .map(|(rest, last)| (rest.trim_end(), last))
}

fn unit_seconds(unit: &str) -> Option<u64> {
    match unit {
        "s" | "second" | "seconds" => Some(1),
        "m" | "minute" | "minutes" => Some(60),
        "h" | "hour" | "hours" => Some(3_600),
        "d" | "day" | "days" => Some(86_400),
        _ => None,
    }
}

fn parse_interval(number: &str, unit: u64) -> Result<Duration, &'static str> {
    let seconds = number
        .parse::<u64>()
        .ok()
        .and_then(|number| number.checked_mul(unit))
        .filter(|seconds| *seconds > 0 && *seconds <= LIFETIME.as_secs())
        .ok_or("The interval must be positive and at most 30 days")?;
    Ok(Duration::from_secs(seconds.div_ceil(60) * 60))
}

pub(crate) fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    for (unit, width) in [("d", 86_400), ("h", 3_600), ("m", 60)] {
        if seconds >= width && seconds.is_multiple_of(width) {
            return format!("{}{unit}", seconds / width);
        }
    }
    format!("{seconds}s")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cadence_and_preserves_prompt_spacing() {
        for (args, minutes, prompt) in [
            ("5m check  the deploy", 5, "check  the deploy"),
            ("check  the deploy every  2 hours", 120, "check  the deploy"),
            ("90s 检查部署", 2, "检查部署"),
            ("检查部署", 10, "检查部署"),
            ("90m review CI", 90, "review CI"),
            ("1d review CI", 1_440, "review CI"),
            ("check every few minutes", 10, "check every few minutes"),
        ] {
            assert_eq!(
                parse(args),
                Ok(Command::Schedule {
                    interval: Duration::from_secs(minutes * 60),
                    prompt,
                })
            );
        }
    }

    #[test]
    fn supports_management_and_rejects_invalid_schedules() {
        assert_eq!(parse(""), Ok(Command::List));
        assert_eq!(parse("cancel 2"), Ok(Command::Cancel(Some(2))));
        assert_eq!(parse("cancel all"), Ok(Command::Cancel(None)));
        for args in ["0m run", "31d run", "5m", "run every 0 days", "cancel x"] {
            assert!(parse(args).is_err(), "{args}");
        }
        assert!(parse(&"a".repeat(MAX_PROMPT_BYTES + 1)).is_err());
    }
}
